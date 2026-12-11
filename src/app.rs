// The Radar window: sidebar, result list and reading pane.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AsyncApp, ClickEvent, ClipboardItem, Context,
    Div, Entity, Focusable, FontWeight, Hsla, KeyBinding, ScrollHandle, SharedString, Stateful,
    Subscription, Svg, WeakEntity, Window, actions, div, linear_color_stop, linear_gradient,
    prelude::*, pulsating_between, px, svg,
};

use crate::api::{self, Kind, LocalIndex, SearchResult};
use crate::selectable_text::SelectableText;
use crate::text_input::{InputEvent, TextInput};
use crate::theme;

actions!(
    radar,
    [
        SelectNext,
        SelectPrevious,
        ClearSelection,
        FocusSearch,
        OpenSelected,
        ToggleSaved,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let context = Some("Radar");
    cx.bind_keys([
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("escape", ClearSelection, context),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-k"
            } else {
                "ctrl-k"
            },
            FocusSearch,
            context,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-o"
            } else {
                "ctrl-o"
            },
            OpenSelected,
            context,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-d"
            } else {
                "ctrl-d"
            },
            ToggleSaved,
            context,
        ),
    ]);
}

const SUGGESTIONS: [&str; 5] = ["heartwood", "radicle", "rust", "nix", "zig"];
const DEBOUNCE: Duration = Duration::from_millis(320);
const TOAST_TIME: Duration = Duration::from_millis(1800);
/// After a failed search, go straight to the fallback for this long.
const SEARCH_RETRY_AFTER: Duration = Duration::from_secs(120);
/// The list is not virtualised, so the fallback shows its best matches only.
const FALLBACK_LIMIT: usize = 200;
/// How long the full fallback notice stays before it shrinks to one line.
const NOTICE_FULL_TIME: Duration = Duration::from_secs(8);

#[derive(Clone, Copy, PartialEq)]
enum View {
    /// Free-text search against the API.
    Search,
    /// The newest items of one kind.
    Latest(Kind),
    /// Items kept in the local index.
    Saved,
}

/// How much room the fallback notice takes.
#[derive(Clone, Copy, PartialEq)]
enum NoticeMode {
    Full,
    Compact,
    Hidden,
}

enum Status {
    Idle,
    Loading,
    Ready,
    Failed(String),
}

pub struct Radar {
    input: Entity<TextInput>,
    view: View,
    filter: Option<Kind>,
    results: Vec<SearchResult>,
    status: Status,
    /// Index into `results`.
    selected: Option<usize>,
    saved: LocalIndex,
    /// Bumped on every new request, so late answers can be dropped.
    generation: u64,
    active_query: String,
    elapsed: Option<Duration>,
    toast: Option<SharedString>,
    toast_generation: u64,
    /// The seed node's repository list, once the fallback has needed it.
    catalogue: Option<Arc<api::Catalogue>>,
    catalogue_loading: bool,
    /// When the search service last failed.
    search_down_at: Option<Instant>,
    /// Shown above the results when they come from the fallback.
    notice: Option<SharedString>,
    /// Shown while loading, when the wait has a reason worth telling.
    loading_note: Option<SharedString>,
    scroll: ScrollHandle,
    /// Set when the app starts with a query: the first answer opens its top hit.
    select_first_on_load: bool,
    /// Chosen by the timer or the user; kept for the whole outage.
    notice_mode: NoticeMode,
    /// True once this outage has been announced with the full notice.
    outage_announced: bool,
    notice_generation: u64,
    /// The reading pane's selectable title and description.
    detail_title: Entity<SelectableText>,
    detail_body: Entity<SelectableText>,
    /// Which result those two currently hold.
    detail_key: Option<String>,
    _input_events: Subscription,
}

impl Radar {
    pub fn new(initial_query: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("Search Radicle", cx));
        let input_events = cx.subscribe(&input, Self::on_input_event);
        window.focus(&input.focus_handle(cx), cx);
        if !initial_query.trim().is_empty() {
            // The change event starts the search.
            input.update(cx, |input, cx| input.set_content(initial_query.trim(), cx));
        }
        Self {
            input,
            view: View::Search,
            filter: None,
            results: Vec::new(),
            status: Status::Idle,
            selected: None,
            saved: LocalIndex::load().unwrap_or_default(),
            generation: 0,
            active_query: String::new(),
            elapsed: None,
            toast: None,
            toast_generation: 0,
            catalogue: None,
            catalogue_loading: false,
            search_down_at: None,
            notice: None,
            loading_note: None,
            scroll: ScrollHandle::new(),
            select_first_on_load: !initial_query.trim().is_empty(),
            notice_mode: NoticeMode::Full,
            outage_announced: false,
            notice_generation: 0,
            detail_title: cx.new(|cx| SelectableText::new(window, cx)),
            detail_body: cx.new(|cx| SelectableText::new(window, cx)),
            detail_key: None,
            _input_events: input_events,
        }
    }

    // --- State changes ---

    fn input_text(&self, cx: &App) -> String {
        self.input.read(cx).content().trim().to_string()
    }

    fn on_input_event(&mut self, _: Entity<TextInput>, event: &InputEvent, cx: &mut Context<Self>) {
        let text = self.input_text(cx);
        match (self.view, event) {
            (View::Search, InputEvent::Changed) if text.is_empty() => self.clear_results(cx),
            (View::Search, InputEvent::Changed) => self.run_query(text, true, cx),
            (View::Search, InputEvent::Submitted) if !text.is_empty() => {
                self.run_query(text, false, cx)
            }
            // In the other views the text only filters what is already loaded.
            _ => {
                self.selected = None;
                cx.notify();
            }
        }
    }

    fn clear_results(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.results.clear();
        self.status = Status::Idle;
        self.selected = None;
        self.elapsed = None;
        self.notice = None;
        self.loading_note = None;
        self.active_query.clear();
        cx.notify();
    }

    fn run_query(&mut self, query: String, debounce: bool, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        self.status = Status::Loading;
        self.active_query = query.clone();
        self.selected = None;
        self.elapsed = None;
        cx.notify();

        cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor().timer(DEBOUNCE).await;
                let still_wanted = this
                    .read_with(cx, |this, _| this.generation == generation)
                    .unwrap_or(false);
                if !still_wanted {
                    return;
                }
            }
            let started = Instant::now();
            let outcome = Self::answer(&this, query, cx).await;
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                this.loading_note = None;
                match outcome {
                    Ok((results, notice)) => {
                        this.results = results;
                        this.announce_outage(notice.is_some(), cx);
                        this.notice = notice;
                        this.status = Status::Ready;
                        if std::mem::take(&mut this.select_first_on_load)
                            && !this.results.is_empty()
                        {
                            this.selected = Some(0);
                        }
                        this.elapsed = Some(started.elapsed());
                    }
                    Err(message) => {
                        this.results.clear();
                        this.notice = None;
                        this.status = Status::Failed(message);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The first fallback answer of an outage shows the full notice for a few
    /// seconds. Later answers keep whatever size it has by then.
    fn announce_outage(&mut self, from_fallback: bool, cx: &mut Context<Self>) {
        if !from_fallback {
            self.outage_announced = false;
            return;
        }
        if self.outage_announced {
            return;
        }
        self.outage_announced = true;
        self.notice_mode = NoticeMode::Full;
        self.notice_generation += 1;
        let generation = self.notice_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_FULL_TIME).await;
            this.update(cx, |this, cx| {
                if this.notice_generation == generation && this.notice_mode == NoticeMode::Full {
                    this.notice_mode = NoticeMode::Compact;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn set_notice_mode(&mut self, mode: NoticeMode, cx: &mut Context<Self>) {
        // A choice by the user cancels the pending automatic shrink.
        self.notice_generation += 1;
        self.notice_mode = mode;
        cx.notify();
    }

    /// Puts the selected result's title and description into the reading
    /// pane's selectable text blocks.
    fn sync_detail(&mut self, cx: &mut Context<Self>) {
        let key = self.selected_result().map(SearchResult::index_key);
        if key == self.detail_key {
            return;
        }
        let (title, body) = match self.selected_result() {
            Some(result) => (
                result.title().to_string(),
                readable_text(result.description(), 6000),
            ),
            None => (String::new(), String::new()),
        };
        self.detail_title
            .update(cx, |text, cx| text.set_text(title, cx));
        self.detail_body
            .update(cx, |text, cx| text.set_text(body, cx));
        self.detail_key = key;
    }

    /// Asks the search service, and the seed node if that fails. Returns the
    /// results with a notice when they came from the fallback.
    async fn answer(
        this: &WeakEntity<Self>,
        query: String,
        cx: &mut AsyncApp,
    ) -> Result<(Vec<SearchResult>, Option<SharedString>), String> {
        let skip_search = this
            .read_with(cx, |this, _| {
                this.search_down_at
                    .is_some_and(|at| at.elapsed() < SEARCH_RETRY_AFTER)
            })
            .unwrap_or(false);
        let mut search_error = "search.radicle.xyz is unreachable".to_string();
        if !skip_search {
            let search_query = query.clone();
            let outcome = cx
                .background_executor()
                .spawn(async move { api::query(&search_query) })
                .await;
            match outcome {
                Ok(results) => {
                    this.update(cx, |this, _| this.search_down_at = None).ok();
                    return Ok((results, None));
                }
                Err(error) => {
                    search_error = format!("{error:#}");
                    this.update(cx, |this, _| this.search_down_at = Some(Instant::now()))
                        .ok();
                }
            }
        }

        let seed = api::seed_host();
        if !api::fallback_can_answer(&query) {
            return Err(format!(
                "{search_error}. The fallback, {seed}, lists repositories only, not issues or patches."
            ));
        }

        // Only one download at a time: a search that arrives while the list is
        // loading waits for it.
        let catalogue = loop {
            let (ready, loading) = this
                .read_with(cx, |this, _| {
                    (this.catalogue.clone(), this.catalogue_loading)
                })
                .map_err(|_| "The window closed".to_string())?;
            if let Some(catalogue) = ready {
                break catalogue;
            }
            if loading {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                continue;
            }
            this.update(cx, |this, cx| {
                this.catalogue_loading = true;
                this.loading_note = Some(
                    format!(
                        "Search is down. Loading the repository list from {seed}. The first time takes up to a minute."
                    )
                    .into(),
                );
                cx.notify();
            })
            .ok();
            let downloaded = cx
                .background_executor()
                .spawn(async move { api::seed_catalogue() })
                .await;
            let stored = downloaded.map(Arc::new);
            this.update(cx, |this, _| {
                this.catalogue_loading = false;
                if let Ok(catalogue) = &stored {
                    this.catalogue = Some(catalogue.clone());
                }
            })
            .ok();
            match stored {
                Ok(catalogue) => break catalogue,
                Err(error) => {
                    return Err(format!(
                        "{search_error}. The fallback did not answer either: {error:#}"
                    ));
                }
            }
        };
        let (results, total) = api::search_catalogue(&catalogue.repos, &query, FALLBACK_LIMIT);
        let mut notice = format!(
            "search.radicle.xyz is unreachable. Showing repositories from {seed}: {} of {total} matches, name matches first. Issues and patches are not available.",
            results.len()
        );
        if !catalogue.complete {
            notice.push_str(" The list is partial: the seed node did not send every page.");
        }
        Ok((results, Some(notice.into())))
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        self.view = view;
        self.filter = None;
        self.selected = None;
        match view {
            View::Search => {
                let text = self.input_text(cx);
                if text.is_empty() {
                    self.clear_results(cx);
                } else {
                    self.run_query(text, false, cx);
                }
            }
            View::Latest(kind) => {
                self.input.update(cx, |input, cx| input.set_content("", cx));
                self.run_query(format!("type:{}", kind.query_name()), false, cx);
            }
            View::Saved => {
                self.input.update(cx, |input, cx| input.set_content("", cx));
                self.generation += 1;
                self.results = self.saved.sorted();
                self.status = Status::Ready;
                self.elapsed = None;
                self.notice = None;
                self.loading_note = None;
                self.active_query.clear();
            }
        }
        cx.notify();
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        if !self.active_query.is_empty() {
            self.run_query(self.active_query.clone(), false, cx);
        }
    }

    /// Text that narrows the loaded results. The Search view sends its text to
    /// the API instead.
    fn local_filter_text(&self, cx: &App) -> String {
        if self.view == View::Search {
            String::new()
        } else {
            self.input_text(cx)
        }
    }

    /// Indices into `results` that pass the text filter and the kind tab.
    fn visible(&self, cx: &App) -> Vec<usize> {
        let text = self.local_filter_text(cx);
        self.results
            .iter()
            .enumerate()
            .filter(|(_, result)| {
                self.filter.is_none_or(|kind| result.kind() == kind) && result.matches_text(&text)
            })
            .map(|(ix, _)| ix)
            .collect()
    }

    fn count(&self, kind: Option<Kind>, cx: &App) -> usize {
        let text = self.local_filter_text(cx);
        self.results
            .iter()
            .filter(|result| {
                kind.is_none_or(|kind| result.kind() == kind) && result.matches_text(&text)
            })
            .count()
    }

    fn move_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        let visible = self.visible(cx);
        if visible.is_empty() {
            return;
        }
        let current = self
            .selected
            .and_then(|selected| visible.iter().position(|ix| *ix == selected));
        let next = match current {
            Some(position) => {
                (position as isize + step).clamp(0, visible.len() as isize - 1) as usize
            }
            None if step < 0 => visible.len() - 1,
            None => 0,
        };
        self.selected = Some(visible[next]);
        self.scroll.scroll_to_item(next);
        cx.notify();
    }

    fn selected_result(&self) -> Option<&SearchResult> {
        self.selected.and_then(|ix| self.results.get(ix))
    }

    fn toggle_saved(&mut self, cx: &mut Context<Self>) {
        let Some(result) = self.selected_result().cloned() else {
            return;
        };
        let now_saved = self.saved.toggle(&result);
        match self.saved.save() {
            Ok(()) if now_saved => self.show_toast("Saved to your local index", cx),
            Ok(()) => self.show_toast("Removed from your local index", cx),
            Err(error) => {
                // Put the in-memory state back so it matches the file.
                self.saved.toggle(&result);
                self.show_toast(format!("Could not save: {error:#}"), cx);
            }
        }
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(result) = self.selected_result() {
            cx.open_url(&result.url());
        }
    }

    fn copy(&mut self, text: String, what: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_toast(format!("{what} copied"), cx);
    }

    fn show_toast(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.toast_generation += 1;
        let generation = self.toast_generation;
        self.toast = Some(message.into());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_TIME).await;
            this.update(cx, |this, cx| {
                if this.toast_generation == generation {
                    this.toast = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    // --- Sidebar ---

    fn render_sidebar(&self, cx: &mut Context<Self>) -> Div {
        let search_count = if self.view == View::Search {
            self.results.len()
        } else {
            0
        };
        div()
            .w(px(236.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme::border())
            .bg(linear_gradient(
                180.,
                linear_color_stop(theme::sidebar_top(), 0.),
                linear_color_stop(theme::sidebar_bottom(), 1.),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .pt_4()
                    .pb_3()
                    .child(logo(22.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Radar"),
                    ),
            )
            .child(
                div().px_3().pb_1().child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .h(px(32.))
                        .px_2()
                        .rounded_md()
                        .bg(theme::surface())
                        .border_1()
                        .border_color(theme::border())
                        .child(icon("icons/search.svg", 14., theme::text_faint()))
                        .child(div().flex_1().overflow_hidden().child(self.input.clone()))
                        .child(key_hint(if cfg!(target_os = "macos") {
                            "⌘K"
                        } else {
                            "Ctrl K"
                        })),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .px_3()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(section_label("Discover"))
                    .child(self.nav_item(
                        "nav-search",
                        "icons/search.svg",
                        "Search",
                        search_count,
                        View::Search,
                        cx,
                    ))
                    .child(section_label("Latest"))
                    .children(Kind::ALL.map(|kind| {
                        let (id, count) = match kind {
                            Kind::Repo => ("nav-repos", 0),
                            Kind::Issue => ("nav-issues", 0),
                            Kind::Patch => ("nav-patches", 0),
                        };
                        self.nav_item(
                            id,
                            theme::kind_icon(kind),
                            kind.label(),
                            count,
                            View::Latest(kind),
                            cx,
                        )
                    }))
                    .child(section_label("Library"))
                    .child(self.nav_item(
                        "nav-saved",
                        "icons/bookmark.svg",
                        "Saved",
                        self.saved.entries.len(),
                        View::Saved,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(theme::border())
                    .child(icon("icons/seed.svg", 16., theme::accent()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_xs().child("search.radicle.xyz"))
                            .child(
                                div()
                                    .text_size(px(10.))
                                    .text_color(theme::text_faint())
                                    .child("Built with rad-meta and GPUI"),
                            ),
                    ),
            )
    }

    fn nav_item(
        &self,
        id: &'static str,
        icon_path: &'static str,
        label: &'static str,
        count: usize,
        view: View,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.view == view;
        let color = if active {
            theme::text()
        } else {
            theme::text_dim()
        };
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_2()
            .h(px(30.))
            .px_2()
            .rounded_md()
            .cursor_pointer()
            .text_color(color)
            .when(active, |el| el.bg(theme::selected()))
            .when(!active, |el| el.hover(|style| style.bg(theme::hover())))
            .child(icon(icon_path, 15., color))
            .child(div().flex_1().child(label))
            .when(count > 0, |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(theme::text_faint())
                        .child(count.to_string()),
                )
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_view(view, cx)))
    }

    // --- Result list ---

    fn render_list(&self, visible: &[usize], cx: &mut Context<Self>) -> Div {
        let heading = match self.view {
            View::Search if self.active_query.is_empty() => "Search".to_string(),
            View::Search => format!("Results for \"{}\"", self.active_query),
            View::Latest(kind) => format!("Latest {}", kind.label().to_lowercase()),
            View::Saved => "Saved".to_string(),
        };
        let summary = match (&self.status, self.elapsed) {
            (Status::Ready, Some(elapsed)) => {
                format!("{} · {} ms", visible.len(), elapsed.as_millis())
            }
            (Status::Ready, None) => visible.len().to_string(),
            (Status::Loading, _) if self.loading_note.is_some() => "Loading…".to_string(),
            (Status::Loading, _) => "Searching…".to_string(),
            _ => String::new(),
        };

        let body: AnyElement = match &self.status {
            Status::Idle => self.render_idle(cx).into_any_element(),
            Status::Loading => render_skeleton().into_any_element(),
            Status::Failed(message) => self.render_error(message.clone(), cx).into_any_element(),
            Status::Ready if visible.is_empty() => {
                let hint = match self.view {
                    View::Saved if self.saved.entries.is_empty() => {
                        "Nothing saved yet. Open a result and press Save."
                    }
                    View::Search => "No results. Try a different search.",
                    _ => "Nothing matches that filter.",
                };
                empty_state("icons/search.svg", "Nothing here", hint).into_any_element()
            }
            Status::Ready => div()
                .id("results")
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .pb_2()
                .children(
                    visible
                        .iter()
                        .map(|ix| self.render_row(*ix, &self.results[*ix], cx)),
                )
                .into_any_element(),
        };

        div()
            .w(px(404.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(theme::list_bg())
            .border_r_1()
            .border_color(theme::border())
            .child(
                toolbar()
                    .child(self.tab("tab-all", "All", None, cx))
                    .children(Kind::ALL.map(|kind| {
                        let id = match kind {
                            Kind::Repo => "tab-repos",
                            Kind::Issue => "tab-issues",
                            Kind::Patch => "tab-patches",
                        };
                        self.tab(id, kind.label(), Some(kind), cx)
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .px_4()
                    .pt_3()
                    .pb_2()
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::text_faint())
                    .child(div().truncate().child(heading.to_uppercase()))
                    .when(
                        self.notice.is_some()
                            && self.notice_mode == NoticeMode::Hidden
                            && matches!(self.status, Status::Ready),
                        |el| {
                            el.child(
                                div()
                                    .id("notice-show")
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .text_color(theme::kind_color(Kind::Issue))
                                    .hover(|style| style.text_color(theme::text()))
                                    .child("FALLBACK")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.set_notice_mode(NoticeMode::Compact, cx)
                                    })),
                            )
                        },
                    )
                    .child(div().flex_shrink_0().child(summary)),
            )
            .when_some(self.banner(cx), |el, banner| el.child(banner))
            .child(body)
    }

    /// The fallback notice, or the reason a load is taking long.
    fn banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let color = theme::kind_color(Kind::Issue);
        let frame = || {
            div()
                .mx_3()
                .mb_2()
                .px_3()
                .flex()
                .gap_2()
                .rounded_lg()
                .bg(color.opacity(0.1))
                .border_1()
                .border_color(color.opacity(0.3))
                .text_xs()
                .line_height(px(17.))
                .text_color(theme::text_dim())
        };
        let link = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .text_color(theme::accent())
                .cursor_pointer()
                .hover(|style| style.text_color(theme::text()))
                .child(label)
        };

        match &self.status {
            Status::Loading => {
                let note = self.loading_note.clone()?;
                Some(
                    frame()
                        .py_2()
                        .child(div().pt(px(1.)).child(icon("icons/alert.svg", 14., color)))
                        .child(div().flex_1().overflow_hidden().child(note))
                        .into_any_element(),
                )
            }
            Status::Ready => {
                let notice = self.notice.clone()?;
                match self.notice_mode {
                    NoticeMode::Hidden => None,
                    NoticeMode::Compact => Some(
                        frame()
                            .id("notice-compact")
                            .py(px(5.))
                            .items_center()
                            .cursor_pointer()
                            .hover(|style| style.bg(color.opacity(0.16)))
                            .child(icon("icons/alert.svg", 13., color))
                            .child(div().flex_1().truncate().child(format!(
                                "Search is down. Repositories from {}.",
                                api::seed_host()
                            )))
                            .child(icon("icons/down.svg", 13., theme::text_faint()))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.set_notice_mode(NoticeMode::Full, cx)
                            }))
                            .into_any_element(),
                    ),
                    NoticeMode::Full => Some(
                        frame()
                            .py_2()
                            .child(div().pt(px(1.)).child(icon("icons/alert.svg", 14., color)))
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(notice)
                                    .child(
                                        div()
                                            .flex()
                                            .flex_wrap()
                                            .gap_3()
                                            .child(
                                                link("retry-search", "Try search again").on_click(
                                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                                        this.search_down_at = None;
                                                        this.retry(cx);
                                                    }),
                                                ),
                                            )
                                            .child(link("notice-minimize", "Minimize").on_click(
                                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    this.set_notice_mode(NoticeMode::Compact, cx)
                                                }),
                                            ))
                                            .child(link("notice-hide", "Hide").on_click(
                                                cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    this.set_notice_mode(NoticeMode::Hidden, cx)
                                                }),
                                            )),
                                    ),
                            )
                            .into_any_element(),
                    ),
                }
            }
            _ => None,
        }
    }

    fn tab(
        &self,
        id: &'static str,
        label: &'static str,
        kind: Option<Kind>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.filter == kind;
        let count = self.count(kind, cx);
        div()
            .id(id)
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(28.))
            .px_2()
            .rounded_md()
            .cursor_pointer()
            .text_color(if active {
                theme::text()
            } else {
                theme::text_dim()
            })
            .when(active, |el| {
                el.bg(theme::surface()).font_weight(FontWeight::MEDIUM)
            })
            .when(!active, |el| el.hover(|style| style.bg(theme::hover())))
            .child(label)
            .when(count > 0, |el| {
                el.child(
                    div()
                        .text_xs()
                        .text_color(theme::text_faint())
                        .child(count.to_string()),
                )
            })
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.filter = kind;
                this.selected = None;
                cx.notify();
            }))
    }

    fn render_row(
        &self,
        ix: usize,
        result: &SearchResult,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.selected == Some(ix);
        let saved = self.saved.contains(result);
        let kind = result.kind();
        let title = result.title().to_string();
        let subtitle = match kind {
            Kind::Repo => short(result.rid(), 14, 6),
            Kind::Issue => format!("Issue · {}", short(result.rid(), 10, 4)),
            Kind::Patch => format!("Patch · {}", short(result.rid(), 10, 4)),
        };
        let preview = one_line(result.description(), 160);

        div()
            .id(("row", ix))
            .mx_2()
            .px_2()
            .py(px(9.))
            .flex()
            .gap(px(10.))
            .rounded_lg()
            .cursor_pointer()
            .when(selected, |el| el.bg(theme::selected()))
            .when(!selected, |el| el.hover(|style| style.bg(theme::hover())))
            .child(
                div().w(px(6.)).pt(px(12.)).flex_shrink_0().child(
                    div()
                        .size(px(6.))
                        .rounded_full()
                        .when(saved, |el| el.bg(theme::accent())),
                ),
            )
            .child(avatar(&title, 30.))
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(theme::text_faint())
                                    .child(result.updated()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_xs()
                            .text_color(theme::text_dim())
                            .child(icon(theme::kind_icon(kind), 12., theme::kind_color(kind)))
                            .child(div().truncate().child(subtitle)),
                    )
                    .when(!preview.is_empty(), |el| {
                        el.child(
                            div()
                                .text_xs()
                                .text_color(theme::text_faint())
                                .truncate()
                                .child(preview),
                        )
                    }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.selected = Some(ix);
                cx.notify();
            }))
    }

    fn render_idle(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .px_6()
            .child(logo(56.))
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Search the Radicle network"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme::text_dim())
                    .child("Repositories, issues and patches, without cloning anything."),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_2()
                    .pt_2()
                    .children(SUGGESTIONS.iter().enumerate().map(|(ix, suggestion)| {
                        let suggestion = *suggestion;
                        div()
                            .id(("suggestion", ix))
                            .px_3()
                            .py_1()
                            .rounded_full()
                            .border_1()
                            .border_color(theme::border())
                            .text_xs()
                            .text_color(theme::text_dim())
                            .cursor_pointer()
                            .hover(|style| style.bg(theme::hover()).text_color(theme::text()))
                            .child(suggestion)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.input
                                    .update(cx, |input, cx| input.set_content(suggestion, cx));
                            }))
                    })),
            )
    }

    fn render_error(&self, message: String, cx: &mut Context<Self>) -> Div {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .px_6()
            .child(icon("icons/alert.svg", 28., theme::danger()))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("The search did not go through"),
            )
            .child(div().text_xs().text_color(theme::text_dim()).child(message))
            .child(
                button("retry", "icons/refresh.svg", "Try again")
                    .border_1()
                    .border_color(theme::border())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.retry(cx))),
            )
    }

    // --- Reading pane ---

    fn render_detail(&self, cx: &mut Context<Self>) -> Div {
        let pane = div()
            .flex_1()
            .h_full()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(theme::bg());

        let Some(result) = self.selected_result().cloned() else {
            return pane.child(toolbar()).child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(logo(72.))
                    .child(
                        div()
                            .text_color(theme::text_dim())
                            .child("Pick a result to read it here"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .pt_2()
                            .text_xs()
                            .text_color(theme::text_faint())
                            .child(shortcut("↑ ↓", "move"))
                            .child(shortcut("Ctrl O", "open"))
                            .child(shortcut("Ctrl D", "save"))
                            .child(shortcut("Esc", "close")),
                    ),
            );
        };

        let kind = result.kind();
        let saved = self.saved.contains(&result);
        let rid = result.rid().to_string();
        let url = result.url();
        let title = result.title().to_string();
        let kind_name = match kind {
            Kind::Repo => "Repository",
            Kind::Issue => "Issue",
            Kind::Patch => "Patch",
        };

        let actions = toolbar()
            .child(
                button("open", "icons/external.svg", "Open")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_selected(cx))),
            )
            .child(button("copy-rid", "icons/copy.svg", "Copy RID").on_click({
                let rid = rid.clone();
                cx.listener(move |this, _: &ClickEvent, _, cx| this.copy(rid.clone(), "RID", cx))
            }))
            .child(
                button("copy-link", "icons/link.svg", "Copy link").on_click({
                    let url = url.clone();
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.copy(url.clone(), "Link", cx)
                    })
                }),
            )
            .child(
                button(
                    "save",
                    if saved {
                        "icons/bookmark-filled.svg"
                    } else {
                        "icons/bookmark.svg"
                    },
                    if saved { "Saved" } else { "Save" },
                )
                .when(saved, |el| el.text_color(theme::accent()))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_saved(cx))),
            )
            .child(div().flex_1())
            .child(
                icon_button("previous", "icons/up.svg").on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.move_selection(-1, cx)),
                ),
            )
            .child(
                icon_button("next", "icons/down.svg").on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.move_selection(1, cx)),
                ),
            );

        let body = if result.description().trim().is_empty() {
            div()
                .text_color(theme::text_faint())
                .child("No description.")
        } else {
            div()
                .text_size(px(14.))
                .line_height(px(22.))
                .child(self.detail_body.clone())
        };

        let mut cards = div().flex().flex_wrap().gap_3();
        let mut extras = div().flex().flex_col().gap_3();
        match &result {
            SearchResult::Repo(repo) => {
                cards = cards
                    .child(stat_card(
                        "icons/seed.svg",
                        theme::kind_color(Kind::Repo),
                        repo.seeding.unwrap_or(0).to_string(),
                        "Seeds",
                    ))
                    .child(stat_card(
                        "icons/patch.svg",
                        theme::kind_color(Kind::Patch),
                        repo.patches.unwrap_or(0).to_string(),
                        "Patches",
                    ))
                    .child(stat_card(
                        "icons/issue.svg",
                        theme::kind_color(Kind::Issue),
                        repo.issues.unwrap_or(0).to_string(),
                        "Issues",
                    ));
                let clone_command = format!("rad clone {rid}");
                extras = extras.child(self.copy_line(
                    "clone",
                    "icons/terminal.svg",
                    "Clone",
                    clone_command,
                    "Clone command",
                    cx,
                ));
                if let Some(head) = &repo.head {
                    extras = extras.child(self.copy_line(
                        "head",
                        "icons/clock.svg",
                        "Head",
                        head.clone(),
                        "Commit",
                        cx,
                    ));
                }
                for (ix, delegate) in repo.delegates.iter().flatten().enumerate() {
                    extras = extras.child(self.copy_line(
                        ("delegate", ix),
                        "icons/user.svg",
                        "Delegate",
                        delegate.clone(),
                        "Delegate",
                        cx,
                    ));
                }
            }
            SearchResult::Issue(_) | SearchResult::Patch(_) => {
                if let Some(id) = result.id() {
                    extras = extras.child(self.copy_line(
                        "item-id",
                        theme::kind_icon(kind),
                        if kind == Kind::Issue {
                            "Issue ID"
                        } else {
                            "Patch ID"
                        },
                        id.to_string(),
                        "ID",
                        cx,
                    ));
                }
            }
        }
        extras = extras.child(self.copy_line(
            "rid",
            "icons/repo.svg",
            "Repository",
            rid.clone(),
            "RID",
            cx,
        ));

        pane.child(actions).child(
            div()
                .id("detail")
                .flex_1()
                .overflow_y_scroll()
                .px(px(36.))
                .py(px(28.))
                .flex()
                .flex_col()
                .gap_5()
                .child(
                    div()
                        .text_size(px(22.))
                        .line_height(px(30.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(self.detail_title.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .pb_4()
                        .border_b_1()
                        .border_color(theme::border())
                        .child(avatar(&title, 32.))
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(icon(
                                            theme::kind_icon(kind),
                                            13.,
                                            theme::kind_color(kind),
                                        ))
                                        .child(kind_name),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme::text_faint())
                                        .font_family(theme::mono_font())
                                        .truncate()
                                        .child(rid.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_xs()
                                .text_color(theme::text_faint())
                                .child(match result.updated() {
                                    updated if updated.is_empty() => String::new(),
                                    updated => format!("Updated {updated}"),
                                }),
                        ),
                )
                .child(body)
                .child(cards)
                .child(extras),
        )
    }

    /// A labelled value in a monospace box. Clicking it copies the value.
    fn copy_line(
        &self,
        id: impl Into<gpui::ElementId>,
        icon_path: &'static str,
        label: &'static str,
        value: String,
        what: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py(px(10.))
            .rounded_lg()
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .cursor_pointer()
            .hover(|style| style.bg(theme::hover()))
            .child(icon(icon_path, 15., theme::text_dim()))
            .child(
                div()
                    .w(px(84.))
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(theme::text_dim())
                    .child(label),
            )
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .text_xs()
                    .font_family(theme::mono_font())
                    .child(value.clone()),
            )
            .child(icon("icons/copy.svg", 14., theme::text_faint()))
            .on_click(
                cx.listener(move |this, _: &ClickEvent, _, cx| this.copy(value.clone(), what, cx)),
            )
    }
}

impl Render for Radar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible(cx);
        // A filter or new results can hide the selected item.
        if let Some(selected) = self.selected
            && !visible.contains(&selected)
        {
            self.selected = None;
        }

        self.sync_detail(cx);

        div()
            .key_context("Radar")
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.move_selection(-1, cx)))
            .on_action(cx.listener(|this, _: &ClearSelection, _, cx| {
                this.selected = None;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                window.focus(&this.input.focus_handle(cx), cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSelected, _, cx| this.open_selected(cx)))
            .on_action(cx.listener(|this, _: &ToggleSaved, _, cx| this.toggle_saved(cx)))
            .relative()
            .size_full()
            .flex()
            .bg(theme::bg())
            .text_color(theme::text())
            .text_size(px(13.))
            .child(self.render_sidebar(cx))
            .child(self.render_list(&visible, cx))
            .child(self.render_detail(cx))
            .when_some(self.toast.clone(), |el, message| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(24.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_4()
                                .py_2()
                                .rounded_full()
                                .bg(gpui::rgb(0x23233a))
                                .border_1()
                                .border_color(theme::border())
                                .shadow_lg()
                                .text_xs()
                                .child(message),
                        ),
                )
            })
    }
}

// --- Small building blocks ---

fn icon(path: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(path)
        .size(px(size))
        .flex_shrink_0()
        .text_color(color)
}

fn toolbar() -> Div {
    div()
        .h(px(44.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap_1()
        .px_3()
        .border_b_1()
        .border_color(theme::border())
}

fn button(id: &'static str, icon_path: &'static str, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(28.))
        .px_2()
        .rounded_md()
        .cursor_pointer()
        .text_color(theme::text_dim())
        .hover(|style| style.bg(theme::hover()).text_color(theme::text()))
        .child(icon(icon_path, 14., theme::text_dim()))
        .child(label)
}

fn icon_button(id: &'static str, icon_path: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(|style| style.bg(theme::hover()))
        .child(icon(icon_path, 15., theme::text_dim()))
}

fn section_label(label: &'static str) -> Div {
    div()
        .px_2()
        .pt_4()
        .pb_1()
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_faint())
        .child(label.to_uppercase())
}

fn key_hint(label: &'static str) -> Div {
    div()
        .flex_shrink_0()
        .px(px(5.))
        .rounded_sm()
        .border_1()
        .border_color(theme::border())
        .text_size(px(10.))
        .text_color(theme::text_faint())
        .child(label)
}

fn shortcut(keys: &'static str, label: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(key_hint(keys))
        .child(label)
}

fn avatar(name: &str, size: f32) -> Div {
    div()
        .size(px(size))
        .flex_shrink_0()
        .rounded_full()
        .bg(theme::avatar_color(name))
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size * 0.36))
        .font_weight(FontWeight::BOLD)
        .text_color(theme::bg())
        .child(theme::initials(name))
}

fn logo(size: f32) -> Div {
    div()
        .size(px(size))
        .flex_shrink_0()
        .rounded_full()
        .border_1()
        .border_color(theme::accent().opacity(0.45))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .size(px(size * 0.6))
                .rounded_full()
                .border_1()
                .border_color(theme::accent().opacity(0.8))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .size(px((size * 0.2).max(3.)))
                        .rounded_full()
                        .bg(theme::kind_color(Kind::Repo)),
                ),
        )
}

fn stat_card(icon_path: &'static str, color: Hsla, value: String, label: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .w(px(150.))
        .px_3()
        .py(px(10.))
        .rounded_lg()
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border())
        .child(
            div()
                .size(px(30.))
                .flex_shrink_0()
                .rounded_md()
                .bg(color.opacity(0.18))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(icon_path, 16., color)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(value))
                .child(div().text_xs().text_color(theme::text_faint()).child(label)),
        )
}

fn empty_state(icon_path: &'static str, title: &'static str, hint: &'static str) -> Div {
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .px_6()
        .child(icon(icon_path, 26., theme::text_faint()))
        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
        .child(div().text_xs().text_color(theme::text_dim()).child(hint))
}

/// Placeholder rows shown while a search is running.
fn render_skeleton() -> Div {
    div().flex_1().overflow_hidden().children((0..7).map(|ix| {
        let bar = |width: f32| div().h(px(9.)).w(px(width)).rounded_sm().bg(theme::hover());
        div()
            .mx_2()
            .px_2()
            .py(px(11.))
            .flex()
            .gap(px(10.))
            .child(div().w(px(6.)).flex_shrink_0())
            .child(
                div()
                    .size(px(30.))
                    .flex_shrink_0()
                    .rounded_full()
                    .bg(theme::hover()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(7.))
                    .pt(px(3.))
                    .child(bar(150. + (ix % 3) as f32 * 30.))
                    .child(bar(240. - (ix % 2) as f32 * 50.)),
            )
            .with_animation(
                ("skeleton", ix as usize),
                Animation::new(Duration::from_millis(1200))
                    .repeat()
                    .with_easing(pulsating_between(0.35, 1.0)),
                |row, delta| row.opacity(delta),
            )
    }))
}

/// Tidies a description for reading: no trailing spaces, at most one blank
/// line in a row, and a length cap.
fn readable_text(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut blank_lines = 0;
    for line in text.trim().lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank_lines += 1;
            if blank_lines > 1 {
                continue;
            }
        } else {
            blank_lines = 0;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(line);
    }
    out.chars().take(max_chars).collect()
}

/// Shortens a long identifier to its start and end.
fn short(text: &str, head: usize, tail: usize) -> String {
    let count = text.chars().count();
    if count <= head + tail + 1 {
        return text.to_string();
    }
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{start}…{end}")
}

/// Collapses whitespace so a description fits one list line.
fn one_line(text: &str, max_chars: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_keeps_both_ends_of_long_ids() {
        assert_eq!(
            short("rad:z3gqcJUoA1n9HaHKufZs5FCSGazv5", 8, 4),
            "rad:z3gq…azv5"
        );
        assert_eq!(short("rad:abc", 8, 4), "rad:abc");
    }

    #[test]
    fn readable_text_keeps_paragraphs_and_drops_extra_blank_lines() {
        assert_eq!(readable_text("  a  \n\n\n\nb \n c\n", 100), "a\n\nb\n c");
        assert_eq!(readable_text("abcdef", 3), "abc");
    }

    #[test]
    fn one_line_collapses_whitespace_and_caps_length() {
        assert_eq!(one_line("a\n\n  b\tc", 10), "a b c");
        assert_eq!(one_line("abcdef", 3), "abc");
    }
}
