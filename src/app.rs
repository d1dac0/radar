// The Radar window: sidebar, result list and reading pane.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AsyncApp, ClickEvent, ClipboardItem, Context,
    Div, Entity, Focusable, FontWeight, Hsla, KeyBinding, Role, ScrollStrategy, SharedString,
    Stateful, Subscription, Svg, UniformListScrollHandle, WeakEntity, Window, WindowControlArea,
    actions, div, linear_color_stop, linear_gradient, prelude::*, pulsating_between, px, svg,
    uniform_list,
};

use crate::api::{self, Kind, LocalIndex, SearchResult};
use crate::i18n::{self, t, tn};
use crate::log;
use crate::markdown;
use crate::recent::{self, Recent};
use crate::selectable_text::SelectableText;
use crate::smooth_scroll::{self, SmoothScroll};
use crate::text_input::{InputEvent, TextInput};
use crate::theme;
use crate::updates;

actions!(
    radar,
    [
        SelectNext,
        SelectPrevious,
        ClearSelection,
        FocusSearch,
        OpenSelected,
        ToggleSaved,
        UndoRemoval,
        FocusNext,
        FocusPrevious,
        PageDown,
        PageUp,
        ScrollToTop,
        ScrollToEnd,
        SpaceDown,
        SpaceUp,
        TextBigger,
        TextSmaller,
        TextNormal,
    ]
);

pub fn bind_keys(cx: &mut App) {
    let context = Some("Radar");
    // Space types in the search box, so it scrolls only outside it.
    let outside_input = Some("Radar && !TextInput");
    cx.bind_keys([
        KeyBinding::new("pagedown", PageDown, context),
        KeyBinding::new("pageup", PageUp, context),
        // In the search box Home and End move the caret: its own bindings
        // are deeper, so they win there.
        KeyBinding::new("home", ScrollToTop, context),
        KeyBinding::new("end", ScrollToEnd, context),
        KeyBinding::new("space", SpaceDown, outside_input),
        KeyBinding::new("shift-space", SpaceUp, outside_input),
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("escape", ClearSelection, context),
        KeyBinding::new("tab", FocusNext, context),
        KeyBinding::new("shift-tab", FocusPrevious, context),
        KeyBinding::new(command_key("k"), FocusSearch, context),
        KeyBinding::new(command_key("o"), OpenSelected, context),
        KeyBinding::new(command_key("d"), ToggleSaved, context),
        // The reading pane's text size. Ctrl + is Ctrl Shift = on many
        // keyboards, so Ctrl = works too.
        KeyBinding::new(command_key("="), TextBigger, context),
        KeyBinding::new(command_key("+"), TextBigger, context),
        KeyBinding::new(command_key("-"), TextSmaller, context),
        KeyBinding::new(command_key("0"), TextNormal, context),
        KeyBinding::new(command_key("z"), UndoRemoval, context),
    ]);
}

/// A command shortcut's keystroke: Cmd on macOS, Ctrl elsewhere. Key
/// bindings need a `'static` string; a handful are made, once, at startup.
fn command_key(key: &str) -> &'static str {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    format!("{modifier}-{key}").leak()
}

/// How a command shortcut is written on screen, matching `command_key`.
fn command_label(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{}", key.to_uppercase())
    } else {
        format!("Ctrl {}", key.to_uppercase())
    }
}

/// The keys the empty reading pane lists.
fn pane_shortcuts() -> [(String, String); 4] {
    [
        ("↑ ↓".to_string(), t!("hint.move")),
        (command_label("o"), t!("hint.open")),
        (command_label("d"), t!("hint.save")),
        ("Esc".to_string(), t!("hint.close")),
    ]
}

const SUGGESTIONS: [&str; 5] = ["heartwood", "radicle", "rust", "nix", "zig"];
const DEBOUNCE: Duration = Duration::from_millis(320);
const TOAST_TIME: Duration = Duration::from_millis(1800);
/// The "Removed" toast stays long enough to reach its Undo button.
const UNDO_TIME: Duration = Duration::from_secs(6);
/// Whether Radar draws the title bar itself, in place of the system's.
pub const CUSTOM_TITLEBAR: bool = cfg!(any(target_os = "windows", target_os = "macos"));
const SIDEBAR_WIDTH: f32 = 236.;
const TITLEBAR_HEIGHT: f32 = 32.;

/// While the search service is down, searches go straight to the seed
/// nodes and the service is asked again in the background: first after this
/// long, then after twice as long each time it is still down, up to
/// `PROBE_LONGEST`.
const PROBE_FIRST: Duration = Duration::from_secs(2 * 60);
const PROBE_LONGEST: Duration = Duration::from_secs(16 * 60);
/// A repository's detail loads once the selection has rested this long, so
/// moving through a list doesn't send a request for every row passed.
const DETAIL_REST: Duration = Duration::from_millis(200);
/// How many repositories' details are kept. The oldest go first.
const DETAIL_CACHE: usize = 50;
/// How long the full fallback notice stays before it shrinks to one line.
const NOTICE_FULL_TIME: Duration = Duration::from_secs(8);
/// Coming back to Search shows the search as it was left, without asking
/// again, if it was left less than this long ago. An older one is shown
/// and refreshed.
const SEARCH_KEPT_FOR: Duration = Duration::from_secs(10 * 60);
/// How much of the last page stays in view after Page Down or Page Up.
const PAGE_OVERLAP: f32 = 48.;
/// Recently updated fetches the last commit date of this many of the most
/// seeded repositories, one request each.
const DATED: usize = 30;
/// How long a fetched commit date is used before it is asked for again.
const DATE_KEPT_FOR: Duration = Duration::from_secs(24 * 60 * 60);
/// The most sort choices a list offers, for the menu's focus handles.
const SORT_CHOICES: usize = 6;
/// A search that only grows or shrinks the one just remembered, within this
/// long, takes its place in the recent searches: typing "hea", then
/// "heartwood", leaves one entry.
const RECENT_REFINE_TIME: Duration = Duration::from_secs(30);

type SearchFn = dyn Fn(&str) -> Result<Vec<SearchResult>, api::SearchError> + Send + Sync;
type FallbackFn = dyn Fn(&str, &api::Cancel) -> anyhow::Result<api::FallbackAnswer> + Send + Sync;
type DetailFn = dyn Fn(&str, &api::Cancel) -> anyhow::Result<api::RepoDetail> + Send + Sync;
type SeedListFn = dyn Fn(&api::Cancel) -> anyhow::Result<api::SeedList> + Send + Sync;
type LastCommitFn = dyn Fn(&str, &api::Cancel) -> anyhow::Result<Option<i64>> + Send + Sync;
type ReleaseFn = dyn Fn() -> anyhow::Result<updates::Release> + Send + Sync;
type LocalReposFn = dyn Fn() -> std::collections::HashSet<String> + Send + Sync;
type CloneFn = dyn Fn(&str, &std::path::Path, &api::Cancel) -> anyhow::Result<std::path::PathBuf>
    + Send
    + Sync;

/// Where Radar gets its data. The tests swap in canned answers.
#[derive(Clone)]
pub struct Backend {
    pub search: Arc<SearchFn>,
    /// Repository search on the seed node, used when `search` fails.
    pub fallback: Arc<FallbackFn>,
    /// Counts, delegate names and README for one repository.
    pub detail: Arc<DetailFn>,
    /// A seed node's repositories, most seeded first.
    pub most_seeded: Arc<SeedListFn>,
    /// The repositories a seed node's operator pinned.
    pub featured: Arc<SeedListFn>,
    /// When a repository last had a commit, for the Recently updated sort.
    pub last_commit: Arc<LastCommitFn>,
    pub index_path: std::path::PathBuf,
    /// The latest published release of Radar.
    pub latest_release: Arc<ReleaseFn>,
    /// Where the update check keeps its state. `None` turns the check off.
    pub updates_path: Option<std::path::PathBuf>,
    /// A marker that the welcome has been shown. `None` never shows it.
    pub welcome_path: Option<std::path::PathBuf>,
    /// Where the picked language is kept. `None` keeps it for this run only.
    pub language_path: Option<std::path::PathBuf>,
    /// Where the reading pane's text size is kept. `None` keeps it for this
    /// run only.
    pub text_size_path: Option<std::path::PathBuf>,
    /// Where the picked theme is kept. `None` keeps it for this run only.
    pub theme_path: Option<std::path::PathBuf>,
    /// The folder the log is written to, opened from the settings. `None`
    /// when there is none.
    pub log_dir: Option<std::path::PathBuf>,
    /// Where the recent searches are kept. `None` remembers none.
    pub recent_path: Option<std::path::PathBuf>,
    /// False with `RADAR_HISTORY=off`: no search is added to the list. A
    /// list kept from before is still shown, so it can be cleared.
    pub keep_history: bool,
    /// Repository ids the local Radicle node already has.
    pub local_repos: Arc<LocalReposFn>,
    /// Clones a repository into a folder with `rad`, until the `Cancel` is
    /// set; `None` without `rad`.
    pub clone: Option<Arc<CloneFn>>,
}

impl Backend {
    /// The real search service, seed node and index file.
    pub fn live() -> Self {
        Self {
            search: Arc::new(api::query),
            fallback: Arc::new(api::seed_search),
            detail: Arc::new(api::repo_detail),
            most_seeded: Arc::new(api::most_seeded),
            featured: Arc::new(api::featured),
            last_commit: Arc::new(api::last_commit),
            index_path: LocalIndex::path(),
            latest_release: Arc::new(updates::latest_release),
            updates_path: updates::state_path(),
            welcome_path: dirs::config_dir().map(|dir| dir.join("radar").join("welcomed")),
            language_path: i18n::setting_path(),
            text_size_path: dirs::config_dir().map(|dir| dir.join("radar").join("text-size")),
            theme_path: theme::setting_path(),
            log_dir: log::path().and_then(|path| path.parent().map(std::path::Path::to_path_buf)),
            recent_path: recent::path(),
            keep_history: !recent::turned_off_by_env(),
            local_repos: Arc::new(crate::local_node::local_repos),
            clone: crate::local_node::find_rad().map(|rad| {
                Arc::new(
                    move |rid: &str, dir: &std::path::Path, cancel: &api::Cancel| {
                        crate::local_node::clone(&rad, rid, dir, cancel)
                    },
                ) as Arc<CloneFn>
            }),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    /// Free-text search against the API.
    Search,
    /// The newest items of one kind.
    Latest(Kind),
    /// Items kept in the local index.
    Saved,
    /// A seed node's repositories, most seeded first.
    MostSeeded,
    /// The repositories a seed node's operator pinned.
    Featured,
}

impl View {
    /// The views listed from a seed node alone, the same whether or not
    /// the search service is up.
    fn is_seed_list(self) -> bool {
        matches!(self, View::MostSeeded | View::Featured)
    }
}

/// How the result list is ordered. Sorting orders what is loaded; it asks
/// for nothing, except Recently updated (see `DATED`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sort {
    /// As the source gave it: best match, newest, saved order, the
    /// operator's order.
    Default,
    Seeders,
    Issues,
    Patches,
    Name,
    /// The last commit first. Most seeded only.
    Updated,
}

impl Sort {
    fn label(self, view: View) -> String {
        match self {
            Sort::Default => match view {
                View::Search => t!("sort.best_match"),
                View::Latest(_) => t!("sort.newest"),
                View::Saved => t!("sort.saved"),
                View::Featured => t!("sort.pinned"),
                View::MostSeeded => t!("sort.seeders"),
            },
            Sort::Seeders => t!("sort.seeders"),
            Sort::Issues => t!("sort.issues"),
            Sort::Patches => t!("sort.patches"),
            Sort::Name => t!("sort.name"),
            Sort::Updated => t!("sort.updated"),
        }
    }
}

/// The last commit dates fetched for Recently updated, by RID.
#[derive(Clone, Copy)]
struct CommitDate {
    /// `None` when the history held no commit.
    time: Option<i64>,
    fetched: Instant,
}

/// What the seed node said about the Most seeded or Featured list on screen.
#[derive(Clone, Debug)]
struct SeedListInfo {
    node: String,
    /// False when the node did not answer most seeded first.
    ordered: bool,
}

/// How much room the fallback notice takes.
#[derive(Clone, Copy, PartialEq)]
enum NoticeMode {
    Full,
    Compact,
    Hidden,
}

/// What is known about a repository beyond its search result.
enum DetailState {
    Loading,
    Ready(Arc<api::RepoDetail>),
    /// Why the load failed. Retried on reselect or with the Retry button.
    Failed(String),
}

impl DetailState {
    /// True when loading again could give more: the load failed, or the
    /// README request did.
    fn retryable(&self) -> bool {
        match self {
            DetailState::Loading => false,
            DetailState::Ready(detail) => detail.readme_error.is_some(),
            DetailState::Failed(_) => true,
        }
    }
}

/// What a toast offers besides its message.
#[derive(Clone)]
enum ToastAction {
    /// Nothing: it goes by itself.
    None,
    /// Saves a removed result again. `at` is where its row was in Saved.
    Undo {
        result: SearchResult,
        at: Option<usize>,
    },
    /// A problem: it stays until it is closed.
    Close,
}

enum Status {
    Idle,
    Loading,
    Ready,
    Failed(SearchFailure),
}

/// Why a search failed. Kept as what happened, and worded when drawn, so a
/// language switch rewords it.
#[derive(Clone, Debug)]
enum SearchFailure {
    /// The service answered but could not take this search: its own words.
    Refused(String),
    /// The service is down and the fallback lists repositories only. `down`
    /// is the service's error; `None` when it was not asked again.
    ReposOnly { down: Option<String>, seed: String },
    /// The service is down and the fallback did not answer either.
    NoAnswer {
        down: Option<String>,
        detail: String,
    },
    /// No seed node gave the Most seeded or Featured list.
    SeedList(String),
}

impl SearchFailure {
    fn text(&self) -> String {
        let down =
            |down: &Option<String>| down.clone().unwrap_or_else(|| t!("fallback.unreachable"));
        match self {
            SearchFailure::Refused(error) => error.clone(),
            SearchFailure::ReposOnly { down: error, seed } => {
                t!("fallback.repos_only", error = down(error), seed = seed)
            }
            SearchFailure::NoAnswer {
                down: error,
                detail,
            } => t!("fallback.no_answer", error = down(error), detail = detail),
            SearchFailure::SeedList(detail) => t!("seeds.failed", detail = detail),
        }
    }
}

/// Where the results on screen came from when search was down. Worded when
/// drawn, like `SearchFailure`.
#[derive(Clone, Debug)]
struct FallbackNotice {
    node: String,
    /// How many results are shown when the node had more.
    capped: Option<usize>,
}

impl FallbackNotice {
    fn text(&self) -> String {
        match self.capped {
            Some(n) => t!("fallback.notice_capped", node = self.node, n = n),
            None => t!("fallback.notice", node = self.node),
        }
    }
}

/// The Search view as it was left for Saved or Latest, put back on return.
struct SearchSnapshot {
    text: String,
    results: Vec<SearchResult>,
    /// The results answered the text; otherwise it is asked again.
    ready: bool,
    selected: Option<usize>,
    filter: Option<Kind>,
    active_query: String,
    results_query: String,
    stale: Option<SearchFailure>,
    elapsed: Option<Duration>,
    notice: Option<FallbackNotice>,
    fallback_node: Option<String>,
    /// The list's own scroll handle, so it comes back where it was.
    scroll: UniformListScrollHandle,
    taken: Instant,
}

/// How a key moves the reading pane.
#[derive(Clone, Copy)]
enum PaneScroll {
    PageDown,
    PageUp,
    Top,
    End,
}

pub struct Radar {
    backend: Backend,
    input: Entity<TextInput>,
    view: View,
    filter: Option<Kind>,
    results: Vec<SearchResult>,
    /// Bumped whenever `results` is replaced, so what is worked out from
    /// them is worked out again.
    results_version: u64,
    /// Each result's row text, by index into `results`, made the first time
    /// the row is drawn. Made again when the results or the language change.
    rows: Vec<Option<Rc<RowText>>>,
    rows_lang: i18n::Lang,
    /// Which results pass the text filter and the tab, and the tabs' counts.
    listing: RefCell<Option<Listing>>,
    status: Status,
    /// Index into `results`.
    selected: Option<usize>,
    saved: LocalIndex,
    /// Bumped on every new request, so late answers can be dropped.
    generation: u64,
    active_query: String,
    /// The search the results on screen answered.
    results_query: String,
    /// Why the last search failed, while the earlier results stay on screen.
    stale: Option<SearchFailure>,
    elapsed: Option<Duration>,
    toast: Option<SharedString>,
    /// What the toast offers besides its message.
    toast_action: ToastAction,
    toast_generation: u64,
    /// Holds the toast's buttons, to know when one has the keyboard.
    toast_focus: gpui::FocusHandle,
    /// One of the toast's buttons has the keyboard: it doesn't go yet.
    toast_held: bool,
    /// When the search service last failed. While set, searches go straight
    /// to the seed nodes.
    search_down_at: Option<Instant>,
    /// How long until the service is asked again in the background.
    probe_wait: Duration,
    /// Bumped when the outage ends or a new probe is planned, so an older
    /// planned probe does nothing.
    probe_generation: u64,
    /// Shown above the results when they come from the fallback.
    notice: Option<FallbackNotice>,
    /// Host name of the seed node that gave the results on screen.
    fallback_node: Option<String>,
    scroll: UniformListScrollHandle,
    /// Set when the app starts with a query: the first answer opens its top hit.
    select_first_on_load: bool,
    /// Chosen by the timer or the user; kept for the whole outage.
    notice_mode: NoticeMode,
    /// True once this outage has been announced with the full notice.
    outage_announced: bool,
    notice_generation: u64,
    /// The reading pane's selectable title and description.
    detail_title: Entity<SelectableText>,
    /// The description, as formatted Markdown, drawn only near the view.
    detail_body: Vec<markdown::Node>,
    /// The README of the repository named in `readme_for`.
    readme: Vec<markdown::Node>,
    readme_for: Option<String>,
    /// Which result those two currently hold: its key, title and
    /// description, cut at `DESCRIPTION_LIMIT`.
    detail_key: Option<(String, String, String)>,
    /// The results version and selection `detail_key` was taken from. While
    /// they stay the same, nothing is compared or copied on a draw.
    detail_seen: Option<(u64, Option<usize>)>,
    /// Extra repository data from the seed node, by RID.
    details: std::collections::HashMap<String, DetailState>,
    /// The names of the repositories in `results`, by RID, so an issue or
    /// patch from one of them is named without asking the seed node.
    repo_names: std::collections::HashMap<String, String>,
    /// "Show repository" searched for one: when that search's answer (by its
    /// generation) has it, it is opened.
    open_on_answer: Option<(u64, String)>,
    /// The RIDs in `details`, least recently selected first.
    detail_order: std::collections::VecDeque<String>,
    /// Bumped on every selection change, so a pending detail load for a row
    /// the selection only passed through is dropped.
    detail_wait: u64,
    /// A newer release of Radar, when one is out.
    update: Option<updates::Release>,
    /// The first start on this computer: the reading pane says what Radar
    /// is, and an outage notice starts small.
    first_run: bool,
    /// The language list under the sidebar's language button is open.
    language_menu: bool,
    /// The window's own focus, so the shortcuts keep working when the
    /// focused control goes away (a Retry button replaced by "Loading").
    focus: gpui::FocusHandle,
    /// Stops the running search's fallback when a newer search starts.
    search_cancel: api::Cancel,
    /// Stops a detail load when the selection moves away before it ends.
    detail_cancels: std::collections::HashMap<String, api::Cancel>,
    /// Bumped on every Save or Remove, so only the last write's answer
    /// replaces the saved marks.
    save_generation: u64,
    /// The write of the index running now; the next one waits for it.
    pending_save: Option<gpui::Task<()>>,
    /// Repository ids the local Radicle node has, marked "On this computer".
    local: std::collections::HashSet<String>,
    /// Clones started from the reading pane, by repository id.
    clones: std::collections::HashMap<String, CloneState>,
    /// Stops a running clone: the Cancel button, or Radar quitting.
    clone_cancels: std::collections::HashMap<String, api::Cancel>,
    /// The Search view while Saved or Latest is shown.
    search_snapshot: Option<SearchSnapshot>,
    /// The next change of the box's text was made by Radar, not typed.
    skip_input_change: bool,
    /// The recent searches the start screen offers, newest first.
    recent: Recent,
    /// The search last added to `recent`, and when.
    last_recorded: Option<(String, Instant)>,
    /// While Up steps back through the recent searches: the list as it was
    /// when the stepping began, and which entry the search box shows.
    recall: Option<(Vec<String>, usize)>,
    /// The change to the recent searches' file running now; the next one
    /// waits for it.
    pending_recent: Option<gpui::Task<()>>,
    /// The reading pane's scroll, moved by Page Up, Page Down, Home, End
    /// and Space.
    detail_scroll: gpui::ScrollHandle,
    /// Where End left the pane, while it should stay at the end as a long
    /// README's height becomes known.
    pane_end: Option<gpui::Pixels>,
    /// The result the pane's scroll belongs to.
    scrolled_for: Option<String>,
    /// Whether the wheel and the scroll keys glide (`RADAR_SMOOTH_SCROLL`).
    smooth: bool,
    /// The reading pane's glide and the results list's.
    pane_smooth: SmoothScroll,
    list_smooth: SmoothScroll,
    /// Where the pane and the list were when the last wheel or touchpad
    /// event came, before gpui's own handlers moved them.
    wheel_from: Rc<std::cell::Cell<(gpui::Pixels, gpui::Pixels)>>,
    /// The reading pane itself, a tab stop, so Space can scroll it.
    detail_focus: gpui::FocusHandle,
    /// The results list, where Space scrolls the reading pane too.
    list_focus: gpui::FocusHandle,
    /// The language button and the five languages: the list closes when
    /// focus leaves them.
    language_button: gpui::FocusHandle,
    language_items: Vec<gpui::FocusHandle>,
    _language_blur: Vec<Subscription>,
    /// The settings panel is open.
    settings_open: bool,
    /// The sidebar's Settings button: the keyboard comes back to it when
    /// the panel closes.
    settings_button: gpui::FocusHandle,
    /// The panel's controls.
    settings_focus: SettingsFocus,
    /// Whether the daily check for new versions is on, as the update file
    /// says once it is read.
    update_check_on: bool,
    /// What environment variables set, which the panel can't change.
    overrides: Overrides,
    /// The last write of a setting. The next one waits for it, so the file
    /// ends with the last choice.
    settings_write: Option<gpui::Task<()>>,
    /// The sort chosen in each view, for this run. A view not in here uses
    /// its default.
    sorts: Vec<(View, Sort)>,
    /// The sort list under the list's sort button is open.
    sort_menu: bool,
    /// The sort button and the choices: the list closes when focus leaves
    /// them.
    sort_button: gpui::FocusHandle,
    sort_items: Vec<gpui::FocusHandle>,
    _sort_blur: Vec<Subscription>,
    /// Which node gave the Most seeded or Featured list on screen.
    seed_list: Option<SeedListInfo>,
    /// Last commit dates for Recently updated, by RID, kept for a day.
    commit_dates: std::collections::HashMap<String, CommitDate>,
    /// Stops the dates being fetched when the view or the sort changes.
    dates_cancel: api::Cancel,
    /// Dates are being fetched; the list is sorted by them once all are in.
    dates_loading: bool,
    /// Bumped when a round of dates is in, so the list is sorted again.
    dates_version: u64,
    _input_events: Subscription,
    _appearance: Subscription,
    _activation: gpui::Subscription,
    _quit: Subscription,
    /// The last write of the text size; the next one waits for it.
    text_size_write: Option<gpui::Task<()>>,
}

impl Radar {
    pub fn new(
        initial_query: &str,
        backend: Backend,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(t!("search.placeholder"), cx));
        let input_events = cx.subscribe(&input, Self::on_input_event);
        // Light or dark, following the system, now and when it changes.
        theme::follow(window.appearance());
        let appearance = cx.observe_window_appearance(window, |this, window, cx| {
            this.follow_appearance(window, cx)
        });
        // Coming back to the window may follow a clone in a terminal.
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.refresh_local(cx);
            }
        });
        // No `rad clone` outlives Radar.
        let quit = cx.on_app_quit(|this, _| {
            this.stop_all_clones();
            async {}
        });
        window.focus(&input.focus_handle(cx), cx);
        if !initial_query.trim().is_empty() {
            // The change event starts the search.
            input.update(cx, |input, cx| input.set_content(initial_query.trim(), cx));
        }
        let (saved, index_warning) = LocalIndex::open(&backend.index_path);
        let tab_stop = |cx: &mut Context<Self>| cx.focus_handle().tab_index(0).tab_stop(true);
        let language_button = tab_stop(cx);
        let language_items: Vec<_> = i18n::Lang::ALL.iter().map(|_| tab_stop(cx)).collect();
        // The language list closes when focus leaves it and its button.
        let language_blur = std::iter::once(&language_button)
            .chain(&language_items)
            .map(|handle| {
                cx.on_blur(handle, window, |this: &mut Self, window, cx| {
                    let inside = this.language_button.is_focused(window)
                        || this
                            .language_items
                            .iter()
                            .any(|item| item.is_focused(window));
                    if this.language_menu && !inside {
                        this.language_menu = false;
                        // Focus moves are reported while a frame is drawn:
                        // the list goes in the next one.
                        cx.defer_in(window, |_, _, cx| cx.notify());
                    }
                })
            })
            .collect();
        let settings_focus = SettingsFocus {
            theme: theme::Choice::ALL.iter().map(|_| tab_stop(cx)).collect(),
            language: i18n::Lang::ALL.iter().map(|_| tab_stop(cx)).collect(),
            updates: tab_stop(cx),
            log: tab_stop(cx),
            close: tab_stop(cx),
        };
        let sort_button = tab_stop(cx);
        let sort_items: Vec<_> = (0..SORT_CHOICES).map(|_| tab_stop(cx)).collect();
        // The sort list closes the same way.
        let sort_blur = std::iter::once(&sort_button)
            .chain(&sort_items)
            .map(|handle| {
                cx.on_blur(handle, window, |this: &mut Self, window, cx| {
                    let inside = this.sort_button.is_focused(window)
                        || this.sort_items.iter().any(|item| item.is_focused(window));
                    if this.sort_menu && !inside {
                        this.sort_menu = false;
                        cx.defer_in(window, |_, _, cx| cx.notify());
                    }
                })
            })
            .collect();
        let mut this = Self {
            input,
            view: View::Search,
            filter: None,
            results: Vec::new(),
            results_version: 0,
            rows: Vec::new(),
            rows_lang: i18n::current(),
            listing: RefCell::new(None),
            status: Status::Idle,
            selected: None,
            saved,
            backend,
            generation: 0,
            active_query: String::new(),
            results_query: String::new(),
            stale: None,
            elapsed: None,
            toast: None,
            toast_action: ToastAction::None,
            toast_generation: 0,
            toast_focus: cx.focus_handle(),
            toast_held: false,
            search_down_at: None,
            probe_wait: PROBE_FIRST,
            probe_generation: 0,
            notice: None,
            fallback_node: None,
            scroll: UniformListScrollHandle::new(),
            select_first_on_load: !initial_query.trim().is_empty(),
            notice_mode: NoticeMode::Full,
            outage_announced: false,
            notice_generation: 0,
            detail_title: cx.new(|cx| {
                let mut title = SelectableText::new("detail-title", window, cx);
                title.set_heading(1);
                title
            }),
            detail_body: Vec::new(),
            readme: Vec::new(),
            readme_for: None,
            detail_key: None,
            detail_seen: None,
            details: std::collections::HashMap::new(),
            repo_names: std::collections::HashMap::new(),
            open_on_answer: None,
            detail_order: std::collections::VecDeque::new(),
            detail_wait: 0,
            update: None,
            first_run: false,
            language_menu: false,
            focus: cx.focus_handle(),
            search_cancel: api::Cancel::default(),
            detail_cancels: std::collections::HashMap::new(),
            save_generation: 0,
            pending_save: None,
            local: std::collections::HashSet::new(),
            clones: std::collections::HashMap::new(),
            clone_cancels: std::collections::HashMap::new(),
            search_snapshot: None,
            skip_input_change: false,
            recent: Recent::default(),
            last_recorded: None,
            recall: None,
            pending_recent: None,
            detail_scroll: gpui::ScrollHandle::new(),
            pane_end: None,
            scrolled_for: None,
            smooth: smooth_scroll::enabled(),
            pane_smooth: SmoothScroll::default(),
            list_smooth: SmoothScroll::default(),
            wheel_from: Rc::default(),
            detail_focus: tab_stop(cx),
            list_focus: tab_stop(cx),
            language_button,
            language_items,
            _language_blur: language_blur,
            settings_open: false,
            settings_button: tab_stop(cx),
            settings_focus,
            update_check_on: true,
            overrides: Overrides::from_env(),
            settings_write: None,
            sorts: Vec::new(),
            sort_menu: false,
            sort_button,
            sort_items,
            _sort_blur: sort_blur,
            seed_list: None,
            commit_dates: std::collections::HashMap::new(),
            dates_cancel: api::Cancel::default(),
            dates_loading: false,
            dates_version: 0,
            _input_events: input_events,
            _appearance: appearance,
            _activation: activation,
            _quit: quit,
            text_size_write: None,
        };
        if let Some(warning) = index_warning {
            log::error(&warning);
            this.show_error(warning, cx);
        }
        this.check_for_update(cx);
        this.load_text_size(cx);
        this.load_recent(cx);
        this.first_run = Self::first_start(this.backend.welcome_path.as_deref());
        this.refresh_local(cx);
        this
    }

    /// Reads the reading pane's text size kept from the last run, off the
    /// interface thread.
    fn load_text_size(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.backend.text_size_path.clone() else {
            return;
        };
        let read = cx.background_spawn(async move { read_text_size(&path) });
        cx.spawn(async move |this, cx| {
            let Some(scale) = read.await else {
                return;
            };
            this.update(cx, |_, cx| {
                markdown::set_text_scale(scale);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Makes the reading pane's text `steps` sizes bigger or smaller, or its
    /// normal size with `None`, and keeps it for the next start.
    fn change_text_size(
        &mut self,
        steps: Option<isize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let scale = match steps {
            Some(steps) => markdown::step_scale(markdown::text_scale(), steps),
            None => 1.,
        };
        if scale == markdown::text_scale() {
            return;
        }
        markdown::set_text_scale(scale);
        if let Some(path) = self.backend.text_size_path.clone() {
            let previous = self.text_size_write.take();
            self.text_size_write = Some(cx.background_spawn(async move {
                if let Some(previous) = previous {
                    previous.await;
                }
                if let Err(error) = save_text_size(&path, scale) {
                    log::error(format!(
                        "Could not save the text size to {}: {error}",
                        path.display()
                    ));
                }
            }));
        }
        // Every document in the pane lays itself out again at the new size.
        window.refresh();
        cx.notify();
    }

    /// Reads which repositories the local Radicle node has, off the UI thread.
    fn refresh_local(&mut self, cx: &mut Context<Self>) {
        let local_repos = self.backend.local_repos.clone();
        cx.spawn(async move |this, cx| {
            let local = cx
                .background_executor()
                .spawn(async move { local_repos() })
                .await;
            this.update(cx, |this, cx| {
                if this.local != local {
                    this.local = local;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Asks for a folder, then clones the repository into it with `rad`.
    fn pick_and_clone(&mut self, rid: String, cx: &mut Context<Self>) {
        if self.backend.clone.is_none() || self.clones.get(&rid) == Some(&CloneState::Running) {
            return;
        }
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(t!("clone.picker_prompt").into()),
        });
        cx.spawn(async move |this, cx| {
            let dir = match picked.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Err(error)) => {
                    log::error(format!("Could not open the folder picker: {error:#}"));
                    None
                }
                _ => None,
            };
            if let Some(dir) = dir {
                this.update(cx, |this, cx| this.start_clone(rid, dir, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Clones `rid` into `dir` off the UI thread; one clone per repository.
    fn start_clone(&mut self, rid: String, dir: std::path::PathBuf, cx: &mut Context<Self>) {
        let Some(clone) = self.backend.clone.clone() else {
            return;
        };
        if self.clones.get(&rid) == Some(&CloneState::Running) {
            return;
        }
        self.clones.insert(rid.clone(), CloneState::Running);
        let cancel = api::Cancel::default();
        self.clone_cancels.insert(rid.clone(), cancel.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn({
                    let rid = rid.clone();
                    async move { clone(&rid, &dir, &cancel) }
                })
                .await;
            this.update(cx, |this, cx| {
                this.clone_cancels.remove(&rid);
                let state = match outcome {
                    Ok(path) => {
                        this.refresh_local(cx);
                        CloneState::Done(path)
                    }
                    Err(error) if api::was_cancelled(&error) => CloneState::Cancelled,
                    Err(error) => {
                        log::error(format!("Could not clone {rid}: {error:#}"));
                        match error.downcast_ref::<crate::local_node::TimedOut>() {
                            Some(timed_out) => CloneState::TimedOut(timed_out.0.as_secs() / 60),
                            None => CloneState::Failed(format!("{error:#}")),
                        }
                    }
                };
                this.clones.insert(rid, state);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Stops every running clone, now: Radar is quitting, and may exit
    /// before the threads watching them wake up.
    fn stop_all_clones(&self) {
        for cancel in self.clone_cancels.values() {
            cancel.cancel();
        }
        crate::local_node::end_all_clones();
    }

    /// Stops the clone of `rid`, if one is running. Its state turns to
    /// `Cancelled` once `rad` has ended.
    fn cancel_clone(&mut self, rid: &str) {
        if let Some(cancel) = self.clone_cancels.get(rid) {
            cancel.cancel();
        }
    }

    /// The Clone button and what the last clone of `rid` did.
    fn render_clone(&self, rid: &str, cx: &mut Context<Self>) -> Option<Div> {
        self.backend.clone.as_ref()?;
        let state = self.clones.get(rid);
        let status = match state {
            Some(CloneState::Running) => {
                Some((t!("clone.running"), theme::text_dim(), Role::Status))
            }
            Some(CloneState::Done(path)) => Some((
                t!("clone.done", path = path.display()),
                theme::text_dim(),
                Role::Status,
            )),
            Some(CloneState::Failed(why)) => {
                Some((t!("clone.failed", why = why), theme::danger(), Role::Alert))
            }
            Some(CloneState::TimedOut(minutes)) => Some((
                t!("clone.timed_out", minutes = minutes),
                theme::danger(),
                Role::Alert,
            )),
            Some(CloneState::Cancelled) => {
                Some((t!("clone.cancelled"), theme::text_dim(), Role::Status))
            }
            None => None,
        };
        let running = state == Some(&CloneState::Running);
        let rid = rid.to_string();
        let cancel_rid = rid.clone();
        Some(
            div()
                .flex()
                .items_center()
                .gap_3()
                .when(!running, |el| {
                    el.child(
                        button("clone-rad", "icons/download.svg", t!("clone.button")).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.pick_and_clone(rid.clone(), cx)
                            }),
                        ),
                    )
                })
                .when(running, |el| {
                    el.child(
                        button("clone-cancel", "icons/win-close.svg", t!("clone.cancel")).on_click(
                            cx.listener(move |this, _: &ClickEvent, _, _| {
                                this.cancel_clone(&cancel_rid)
                            }),
                        ),
                    )
                })
                .when_some(status, |el, (text, color, role)| {
                    el.child(
                        div()
                            .id("clone-status")
                            .debug_selector(|| "clone-status".to_string())
                            .role(role)
                            .aria_label(text.clone())
                            .flex_1()
                            .text_xs()
                            .text_color(color)
                            .child(text),
                    )
                }),
        )
    }

    fn is_local(&self, result: &SearchResult) -> bool {
        self.local.contains(result.rid())
    }

    /// True the first time Radar starts here; leaves a marker so it is only
    /// true once.
    /// Shows Radar in `lang` from now on, and remembers it.
    fn set_language(&mut self, lang: i18n::Lang, cx: &mut Context<Self>) {
        i18n::set(lang);
        self.language_menu = false;
        if let Some(path) = self.backend.language_path.clone() {
            self.write_setting(cx, move || {
                i18n::save_setting(&path, lang).map_err(|error| {
                    format!("Could not save the language to {}: {error}", path.display())
                })
            });
        }
        self.update_placeholder(cx);
        // The description and the README hold texts of their own (a picture
        // with no description, the note under a very long one): both are
        // built again on the next render. Notices and errors are worded when
        // drawn, and the rows notice the switch themselves.
        self.detail_key = None;
        self.detail_seen = None;
        self.readme_for = None;
        cx.notify();
    }

    /// What the box says when empty: it searches in Search, and only filters
    /// the loaded list in the other views.
    fn placeholder(view: View) -> String {
        match view {
            View::Search => t!("search.placeholder"),
            View::Saved => t!("search.filter_saved"),
            View::Latest(Kind::Repo) => t!("search.filter_latest_repos"),
            View::Latest(Kind::Issue) => t!("search.filter_latest_issues"),
            View::Latest(Kind::Patch) => t!("search.filter_latest_patches"),
            View::MostSeeded => t!("search.filter_most_seeded"),
            View::Featured => t!("search.filter_featured"),
        }
    }

    fn update_placeholder(&mut self, cx: &mut Context<Self>) {
        let placeholder = Self::placeholder(self.view);
        self.input
            .update(cx, |input, cx| input.set_placeholder(placeholder, cx));
    }

    /// Closes the language list and gives the keyboard back to its button.
    fn close_language_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.language_menu = false;
        window.focus(&self.language_button, cx);
        cx.notify();
    }

    /// Up and Down move between the languages while one has the keyboard.
    /// Returns false when none has it.
    fn move_in_language_menu(&mut self, step: isize, window: &mut Window, cx: &mut App) -> bool {
        if !self.language_menu {
            return false;
        }
        let Some(current) = self
            .language_items
            .iter()
            .position(|item| item.is_focused(window))
        else {
            return false;
        };
        let count = self.language_items.len() as isize;
        let next = (current as isize + step).rem_euclid(count) as usize;
        window.focus(&self.language_items[next], cx);
        true
    }

    /// The button in the sidebar's foot that opens the language list.
    fn render_language_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let current = i18n::current();
        div()
            .id("language")
            .debug_selector(|| "language".to_string())
            .track_focus(&self.language_button)
            .control(Role::Button, t!("language.name", language = current.name()))
            .aria_expanded(self.language_menu)
            .flex()
            .items_center()
            .gap_1()
            .px(px(6.))
            .h(px(24.))
            .rounded_md()
            .cursor_pointer()
            .text_xs()
            .text_color(theme::text_dim())
            .hover(|style| style.bg(theme::hover()).text_color(theme::text()))
            .child(icon("icons/globe.svg", 13., theme::text_dim()))
            .child(current.name())
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.language_menu = !this.language_menu;
                // Opened from the keyboard, the list takes the keyboard, on
                // the language in use.
                if this.language_menu && matches!(event, ClickEvent::Keyboard(_)) {
                    let current = i18n::Lang::ALL
                        .iter()
                        .position(|lang| *lang == i18n::current())
                        .unwrap_or(0);
                    window.focus(&this.language_items[current], cx);
                }
                cx.notify();
            }))
    }

    /// The five languages, above the sidebar's foot while the list is open.
    fn render_language_menu(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.language_menu {
            return None;
        }
        let current = i18n::current();
        Some(
            div()
                .id("language-menu")
                .role(Role::Menu)
                .aria_label(t!("language.menu"))
                .mx_3()
                .mb_2()
                .p_1()
                .flex()
                .flex_col()
                .rounded_lg()
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .children(i18n::Lang::ALL.into_iter().enumerate().map(|(ix, lang)| {
                    let chosen = lang == current;
                    div()
                        .id(("language-item", lang as usize))
                        .debug_selector(move || format!("language-{}", lang.code()))
                        .track_focus(&self.language_items[ix])
                        .control(Role::MenuItemRadio, lang.name())
                        .aria_toggled(if chosen {
                            gpui::Toggled::True
                        } else {
                            gpui::Toggled::False
                        })
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_2()
                        .h(px(28.))
                        .rounded_md()
                        .cursor_pointer()
                        .text_sm()
                        .when(chosen, |el| el.bg(theme::selected()))
                        .when(!chosen, |el| el.hover(|style| style.bg(theme::hover())))
                        .child(div().w(px(14.)).when(chosen, |el| {
                            el.child(icon("icons/check.svg", 13., theme::accent()))
                        }))
                        .child(lang.name())
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.set_language(lang, cx);
                            window.focus(&this.language_button, cx);
                        }))
                })),
        )
    }

    // --- Settings ---

    /// Writes a setting off the interface thread, once the write before it
    /// is done, and logs a failure.
    fn write_setting(
        &mut self,
        cx: &mut Context<Self>,
        write: impl FnOnce() -> Result<(), String> + Send + 'static,
    ) {
        let previous = self.settings_write.take();
        self.settings_write = Some(cx.background_spawn(async move {
            if let Some(previous) = previous {
                previous.await;
            }
            if let Err(error) = write() {
                log::error(error);
            }
        }));
    }

    /// Uses `choice` from now on, and remembers it.
    fn set_theme(&mut self, choice: theme::Choice, window: &mut Window, cx: &mut Context<Self>) {
        if self.overrides.theme.is_some() {
            return;
        }
        theme::set_choice(choice);
        self.follow_appearance(window, cx);
        if let Some(path) = self.backend.theme_path.clone() {
            self.write_setting(cx, move || {
                theme::save_setting(&path, choice).map_err(|error| {
                    format!("Could not save the theme to {}: {error}", path.display())
                })
            });
        }
    }

    /// Opens the folder the log is written to, making it first if nothing
    /// has been logged yet.
    fn open_log_folder(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = self.backend.log_dir.clone() else {
            return;
        };
        cx.spawn(async move |_, cx| {
            let made = cx
                .background_spawn({
                    let dir = dir.clone();
                    async move { std::fs::create_dir_all(&dir) }
                })
                .await;
            if let Err(error) = made {
                log::error(format!("Could not make {}: {error}", dir.display()));
            }
            cx.update(|cx| cx.open_with_system(&dir));
        })
        .detach();
    }

    /// The panel's controls that take the keyboard, in Tab order. Settings
    /// an environment variable holds are not among them.
    fn settings_stops(&self) -> Vec<&gpui::FocusHandle> {
        let focus = &self.settings_focus;
        let mut stops = Vec::new();
        if self.overrides.theme.is_none() {
            stops.extend(&focus.theme);
        }
        stops.extend(&focus.language);
        if self.update_check_changeable() {
            stops.push(&focus.updates);
        }
        if self.backend.log_dir.is_some() {
            stops.push(&focus.log);
        }
        stops.push(&focus.close);
        stops
    }

    fn update_check_changeable(&self) -> bool {
        !self.overrides.updates_off && self.backend.updates_path.is_some()
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = true;
        self.language_menu = false;
        // The keyboard starts on the theme in use, or the first control.
        let first = match self.overrides.theme {
            None => {
                let ix = theme::Choice::ALL
                    .iter()
                    .position(|choice| *choice == theme::choice())
                    .unwrap_or(0);
                self.settings_focus.theme[ix].clone()
            }
            Some(_) => self.settings_stops()[0].clone(),
        };
        window.focus(&first, cx);
        cx.notify();
    }

    /// Closes the panel and gives the keyboard back to the Settings button.
    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        window.focus(&self.settings_button, cx);
        cx.notify();
    }

    /// Tab, Shift Tab, Up and Down while the panel is open: the keyboard
    /// moves between its controls and does not leave it.
    fn move_in_settings(&mut self, step: isize, window: &mut Window, cx: &mut App) {
        let stops = self.settings_stops();
        let count = stops.len() as isize;
        let next = match stops.iter().position(|stop| stop.is_focused(window)) {
            Some(current) => (current as isize + step).rem_euclid(count) as usize,
            None if step < 0 => stops.len() - 1,
            None => 0,
        };
        let next = stops[next].clone();
        window.focus(&next, cx);
    }

    fn first_start(marker: Option<&std::path::Path>) -> bool {
        let Some(marker) = marker else {
            return false;
        };
        if marker.exists() {
            return false;
        }
        let written = marker
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|_| std::fs::write(marker, "The welcome was shown.\n"));
        if let Err(error) = written {
            log::error(format!("Could not write {}: {error}", marker.display()));
        }
        true
    }

    // --- Recent searches ---

    /// Reads the recent searches off the interface thread. A search
    /// remembered before the file is read stays on top.
    fn load_recent(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.backend.recent_path.clone() else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_spawn(async move { Recent::load(&path) })
                .await;
            this.update(cx, |this, cx| {
                let mine = std::mem::replace(&mut this.recent, loaded);
                for search in mine.searches.iter().rev() {
                    this.recent.push(search, None);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Remembers a search that returned results. One that only refines the
    /// search just remembered takes its place. Nothing is kept with
    /// `RADAR_HISTORY=off`.
    fn record_search(&mut self, search: String, cx: &mut Context<Self>) {
        if !self.backend.keep_history || self.backend.recent_path.is_none() {
            return;
        }
        let replaces = self
            .last_recorded
            .as_ref()
            .filter(|(last, at)| {
                at.elapsed() < RECENT_REFINE_TIME && recent::refines(last, &search)
            })
            .map(|(last, _)| last.clone());
        self.recent.push(&search, replaces.as_deref());
        self.last_recorded = Some((search.clone(), Instant::now()));
        self.change_recent_file(recent::Change::Push { search, replaces }, cx);
    }

    /// Forgets the recent searches and removes their file.
    fn clear_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.recent = Recent::default();
        self.last_recorded = None;
        self.recall = None;
        self.change_recent_file(recent::Change::Clear, cx);
        // The link goes with the list; the keyboard goes to the search box.
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    /// Changes the file off the interface thread, one change after another.
    fn change_recent_file(&mut self, change: recent::Change, cx: &mut Context<Self>) {
        let Some(path) = self.backend.recent_path.clone() else {
            return;
        };
        let previous = self.pending_recent.take();
        self.pending_recent = Some(cx.spawn(async move |_, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let outcome = cx
                .background_spawn({
                    let path = path.clone();
                    async move { change.apply(&path) }
                })
                .await;
            // The path and the failure only: never the searches.
            if let Err(error) = outcome {
                log::error(format!(
                    "Could not save the recent searches to {}: {error}",
                    path.display()
                ));
            }
        }));
    }

    /// Up in the search box steps back through the recent searches: from
    /// an empty box with nothing listed, and on from a search it brought
    /// back while no result is selected. Returns false when Up should move
    /// in the list instead.
    fn recall_older(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.view != View::Search || !self.input.focus_handle(cx).is_focused(window) {
            return false;
        }
        let text = self.input.read(cx).content().to_string();
        let stepping = self.selected.is_none()
            && self
                .recall
                .as_ref()
                .is_some_and(|(list, at)| list.get(*at) == Some(&text));
        let (list, at) = if stepping {
            let Some((list, at)) = self.recall.take() else {
                return false;
            };
            // The oldest stays put.
            let next = (at + 1).min(list.len() - 1);
            (list, next)
        } else if text.trim().is_empty()
            && self.results.is_empty()
            && !self.recent.searches.is_empty()
        {
            (self.recent.searches.clone(), 0)
        } else {
            self.recall = None;
            return false;
        };
        let search = list[at].clone();
        self.recall = Some((list, at));
        if search != text {
            // The change starts the search, as typing it would.
            self.input
                .update(cx, |input, cx| input.set_content(&search, cx));
        }
        true
    }

    // --- New releases ---

    /// Shows a newer release already known, and asks GitHub again once a day.
    /// A failed check says nothing and is tried again at the next start.
    fn check_for_update(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.backend.updates_path.clone() else {
            self.update_check_on = false;
            return;
        };
        let latest = self.backend.latest_release.clone();
        // The file is read and written off the interface thread.
        cx.spawn(async move |this, cx| {
            let state = cx
                .background_spawn({
                    let path = path.clone();
                    async move { updates::UpdateState::load(&path) }
                })
                .await;
            let due = state.due(updates::now());
            this.update(cx, |this, cx| {
                this.update_check_on = !state.disabled;
                this.update = state.newer().cloned();
                cx.notify();
            })
            .ok();
            if !due {
                return;
            }
            let state = cx
                .background_spawn(async move {
                    let release = latest().ok()?;
                    let state = updates::UpdateState {
                        checked_at: updates::now(),
                        latest: Some(release),
                        ..updates::UpdateState::load(&path)
                    };
                    if let Err(error) = state.save(&path) {
                        log::error(format!(
                            "Could not save the update check to {}: {error}",
                            path.display()
                        ));
                    }
                    Some(state)
                })
                .await;
            let Some(state) = state else {
                return;
            };
            this.update(cx, |this, cx| {
                this.update = state.newer().cloned();
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Stops the daily check for good, and hides the notice.
    fn turn_off_update_check(&mut self, cx: &mut Context<Self>) {
        self.set_update_check(false, cx);
        self.show_toast(t!("update.turned_off"), cx);
    }

    /// Turns the daily check for new versions on or off, and keeps the
    /// choice in the update file. Turned on, it checks at once if a day has
    /// passed.
    fn set_update_check(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(path) = self.backend.updates_path.clone() else {
            return;
        };
        self.update_check_on = on;
        if !on {
            self.update = None;
        }
        self.write_setting(cx, move || {
            let state = updates::UpdateState {
                disabled: !on,
                ..updates::UpdateState::load(&path)
            };
            state.save(&path).map_err(|error| {
                format!(
                    "Could not save the update setting to {}: {error}",
                    path.display()
                )
            })
        });
        if on {
            // After the write, so the check reads the file as turned on.
            let written = self.settings_write.take();
            self.settings_write = Some(cx.spawn(async move |this, cx| {
                if let Some(written) = written {
                    written.await;
                }
                this.update(cx, |this, cx| this.check_for_update(cx)).ok();
            }));
        }
        cx.notify();
    }

    // --- State changes ---

    /// Switches the theme with the system. Inline code in the description
    /// and the README keeps the colours it was built with, so both are built
    /// again on the next render.
    fn follow_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        theme::follow(window.appearance());
        self.detail_key = None;
        self.detail_seen = None;
        self.readme_for = None;
        window.refresh();
        cx.notify();
    }

    fn input_text(&self, cx: &App) -> String {
        self.input.read(cx).content().trim().to_string()
    }

    fn on_input_event(&mut self, _: Entity<TextInput>, event: &InputEvent, cx: &mut Context<Self>) {
        if matches!(event, InputEvent::Changed) && std::mem::take(&mut self.skip_input_change) {
            // Radar put the text back itself, with its results.
            cx.notify();
            return;
        }
        let text = self.input_text(cx);
        match (self.view, event) {
            // A trailing space, or Enter on the search on screen, asks
            // nothing new.
            (View::Search, InputEvent::Changed | InputEvent::Submitted)
                if self.shows_search(&text) => {}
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

    /// True when `query` is the search already loaded or loading, with no
    /// failure to retry.
    fn shows_search(&self, query: &str) -> bool {
        if query.is_empty() || query != self.active_query {
            return false;
        }
        match self.status {
            Status::Loading => true,
            Status::Ready => self.stale.is_none() && self.results_query == query,
            Status::Idle | Status::Failed(_) => false,
        }
    }

    /// Starts a new search generation: answers to older ones are dropped, and
    /// work still running for them is told to stop.
    fn next_generation(&mut self) -> u64 {
        self.search_cancel.cancel();
        self.search_cancel = api::Cancel::default();
        self.generation += 1;
        self.generation
    }

    fn clear_results(&mut self, cx: &mut Context<Self>) {
        self.next_generation();
        self.set_results(Vec::new());
        self.status = Status::Idle;
        self.selected = None;
        self.elapsed = None;
        self.notice = None;
        self.stale = None;
        self.active_query.clear();
        cx.notify();
    }

    fn run_query(&mut self, query: String, debounce: bool, cx: &mut Context<Self>) {
        // Only the very first search may open its top hit by itself.
        if self.generation > 0 {
            self.select_first_on_load = false;
        }
        let generation = self.next_generation();
        // The results on screen and the open result stay, dimmed, until the
        // answer replaces them.
        self.status = Status::Loading;
        self.active_query = query.clone();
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
            let Some(outcome) = Self::answer(&this, query, generation, cx).await else {
                // A newer request took over; this answer changes nothing.
                return;
            };
            this.update(cx, |this, cx| {
                if this.generation != generation {
                    return;
                }
                match outcome {
                    Ok((results, notice)) => {
                        // The open result stays open if the answer has it.
                        let open = this.selected_result().map(SearchResult::index_key);
                        this.set_results(results);
                        this.selected = open.and_then(|key| {
                            this.results
                                .iter()
                                .position(|result| result.index_key() == key)
                        });
                        this.results_query = this.active_query.clone();
                        this.stale = None;
                        if notice.is_some() {
                            // Only repositories come back from the fallback.
                            this.filter = None;
                        }
                        this.announce_outage(notice.is_some(), cx);
                        this.notice = notice;
                        this.status = Status::Ready;
                        if std::mem::take(&mut this.select_first_on_load)
                            && !this.results.is_empty()
                            && this.selected.is_none()
                        {
                            this.selected = Some(0);
                        }
                        if let Some((_, rid)) =
                            this.open_on_answer.take_if(|(asked, _)| *asked == generation)
                            && let Some(ix) = this.results.iter().position(|result| {
                                matches!(result, SearchResult::Repo(repo) if repo.rid == rid)
                            })
                        {
                            this.open_listed(ix, cx);
                        }
                        this.elapsed = Some(started.elapsed());
                        if this.view == View::Search && !this.results.is_empty() {
                            this.record_search(this.results_query.clone(), cx);
                        }
                    }
                    Err(message) => {
                        this.select_first_on_load = false;
                        // Issues and patches can't be listed during an
                        // outage: move to the view that still works.
                        if this.search_down_at.is_some()
                            && matches!(this.view, View::Latest(Kind::Issue | Kind::Patch))
                        {
                            this.set_view(View::Latest(Kind::Repo), cx);
                            this.show_toast(t!("fallback.toast"), cx);
                            return;
                        }
                        if this.results.is_empty() {
                            this.notice = None;
                            this.status = Status::Failed(message);
                        } else {
                            // Keep what was on screen and say what went wrong.
                            this.stale = Some(message);
                            this.status = Status::Ready;
                        }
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
        // A first impression shouldn't be an outage: on the first start the
        // notice stays one line, and opens on a click.
        if self.first_run {
            self.notice_mode = NoticeMode::Compact;
            return;
        }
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
    fn sync_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Results are only replaced whole, so while the version and the
        // selection stay, the pane does too.
        let seen = (self.results_version, self.selected);
        if self.detail_seen == Some(seen) {
            self.sync_readme(window, cx);
            return;
        }
        self.detail_seen = Some(seen);
        // Compare what the selection shows, not only its key: two results can
        // share a key and still read differently.
        let key = self.selected_result().map(|result| {
            (
                result.index_key(),
                result.title().to_string(),
                cut_description(result.description()).to_string(),
            )
        });
        // Another result opens at its top.
        let open = key.as_ref().map(|(index_key, _, _)| index_key.clone());
        if open != self.scrolled_for {
            self.detail_scroll.set_offset(gpui::point(px(0.), px(0.)));
            self.pane_smooth.stop();
            self.pane_end = None;
            self.scrolled_for = open;
        }
        if key != self.detail_key {
            let (title, body) = match &key {
                Some((_, title, body)) => (title.clone(), body.as_str()),
                None => (String::new(), ""),
            };
            self.detail_title
                .update(cx, |text, cx| text.set_text(title, cx));
            // Like the README: only the blocks near the view are built.
            let mut blocks = markdown::parse(body, markdown::RawHtml::AsText);
            let whole = self
                .selected_result()
                .map_or(0, |result| result.description().len());
            if body.len() < whole {
                blocks.extend(markdown::parse(
                    &t!("detail.description_too_long"),
                    markdown::RawHtml::Strip,
                ));
            }
            let document = cx.new(|_| markdown::Document::new(blocks));
            self.detail_body = vec![markdown::Node::Document(document)];
            self.detail_key = key;
            self.detail_wait += 1;
            let selected_rid = match self.selected_result() {
                Some(SearchResult::Repo(repo)) => Some(repo.rid.clone()),
                // An issue or patch needs its repository's name, from the
                // same call, unless the list already names it.
                Some(result) if !self.repo_names.contains_key(result.rid()) => {
                    Some(result.rid().to_string())
                }
                _ => None,
            };
            // Loads for repositories no longer selected are told to stop.
            for (rid, cancel) in &self.detail_cancels {
                if Some(rid) != selected_rid.as_ref() {
                    cancel.cancel();
                }
            }
            if let Some(rid) = selected_rid {
                self.load_detail_at_rest(rid, cx);
            }
        }
        self.sync_readme(window, cx);
    }

    /// Builds the README view once the selected repository's detail is in.
    fn sync_readme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rid = match self.selected_result() {
            Some(SearchResult::Repo(repo)) => Some(repo.rid.clone()),
            _ => None,
        };
        if rid == self.readme_for {
            return;
        }
        let detail = rid.as_ref().and_then(|rid| match self.details.get(rid) {
            Some(DetailState::Ready(detail)) => Some(detail.clone()),
            _ => None,
        });
        let Some(detail) = detail else {
            // Not loaded yet, or nothing selected: show no stale README.
            self.readme.clear();
            self.readme_for = None;
            return;
        };
        self.readme.clear();
        self.readme_for = rid.clone();
        let Some(readme) = detail.readme.clone() else {
            return;
        };
        // A long README takes a while to parse: do it off the UI thread,
        // then show it as a document that lays out only what is in view.
        // Its relative links open the repository's files through the node
        // the README came from.
        let node = api::link_node(detail.node.as_deref(), None, api::first_seed_host);
        let files = api::app_files_url(&node, rid.as_deref().unwrap_or_default());
        let parse = cx.background_spawn(async move { readme_blocks(&readme, &files) });
        cx.spawn_in(window, async move |this, cx| {
            let blocks = parse.await;
            this.update(cx, |this, cx| {
                if this.readme_for == rid {
                    let document = cx.new(|_| markdown::Document::new(blocks));
                    this.readme = vec![markdown::Node::Document(document)];
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Loads a repository's detail once the selection has rested on it.
    fn load_detail_at_rest(&mut self, rid: String, cx: &mut Context<Self>) {
        if !self.details.get(&rid).is_none_or(DetailState::retryable) {
            // Already here or on its way: no need to wait.
            self.load_detail(rid, cx);
            return;
        }
        let wait = self.detail_wait;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DETAIL_REST).await;
            this.update(cx, |this, cx| {
                if this.detail_wait == wait {
                    this.load_detail(rid, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Fetches a repository's counts, delegate names and README. A detail
    /// that is loaded or loading is reused; a failed one is loaded again.
    fn load_detail(&mut self, rid: String, cx: &mut Context<Self>) {
        self.detail_order.retain(|known| *known != rid);
        self.detail_order.push_back(rid.clone());
        if !self.details.get(&rid).is_none_or(DetailState::retryable) {
            return;
        }
        self.details.insert(rid.clone(), DetailState::Loading);
        while self.details.len() > DETAIL_CACHE {
            let Some(oldest) = self.detail_order.pop_front() else {
                break;
            };
            self.details.remove(&oldest);
        }
        cx.notify();
        let detail = self.backend.detail.clone();
        let cancel = api::Cancel::default();
        self.detail_cancels.insert(rid.clone(), cancel.clone());
        cx.spawn(async move |this, cx| {
            let outcome = cx
                .background_executor()
                .spawn({
                    let rid = rid.clone();
                    async move { detail(&rid, &cancel) }
                })
                .await;
            this.update(cx, |this, cx| {
                this.detail_cancels.remove(&rid);
                if !matches!(this.details.get(&rid), Some(DetailState::Loading)) {
                    // Dropped from the cache while it loaded.
                    return;
                }
                let state = match outcome {
                    Ok(mut detail) => {
                        keep_readme_limit(&mut detail);
                        // A saved repository catches up with its node.
                        this.refresh_saved(&rid, &detail, cx);
                        DetailState::Ready(Arc::new(detail))
                    }
                    // Stopped because the selection moved on: forget it, so
                    // it loads afresh if it is selected again.
                    Err(error) if api::was_cancelled(&error) => {
                        this.details.remove(&rid);
                        return;
                    }
                    Err(error) => {
                        log::error(format!("Could not load {rid}: {error:#}"));
                        DetailState::Failed(format!("{error:#}"))
                    }
                };
                let named = matches!(&state, DetailState::Ready(detail) if detail.name.is_some());
                this.details.insert(rid.clone(), state);
                if named {
                    this.forget_rows_of(&rid);
                }
                // A README shown for this repository is built again.
                if this.readme_for.as_ref() == Some(&rid) {
                    this.readme_for = None;
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Records whether the search service is down, and redraws when that
    /// changes.
    fn set_search_down(&mut self, down: bool, cx: &mut Context<Self>) {
        let was_down = self.search_down_at.is_some();
        self.search_down_at = down.then(Instant::now);
        if down && !was_down {
            self.plan_probe(cx);
        }
        if !down {
            // The service answers: no probe is needed, and the next outage
            // starts again from the shortest wait.
            self.probe_generation += 1;
            self.probe_wait = PROBE_FIRST;
        }
        if was_down != down {
            cx.notify();
        }
    }

    /// Asks the search service again after `probe_wait`, in the background.
    /// While it is still down the wait doubles, up to `PROBE_LONGEST`. Once it
    /// answers, Radar goes back to it, and results on screen that came from
    /// the seed nodes are asked for again.
    fn plan_probe(&mut self, cx: &mut Context<Self>) {
        self.probe_generation += 1;
        let generation = self.probe_generation;
        let wait = self.probe_wait;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let Ok(Some((search, query))) = this.read_with(cx, |this, _| {
                (this.probe_generation == generation && this.search_down_at.is_some()).then(|| {
                    let query = if this.active_query.is_empty() {
                        format!("type:{}", Kind::Repo.query_name())
                    } else {
                        this.active_query.clone()
                    };
                    (this.backend.search.clone(), query)
                })
            }) else {
                return;
            };
            let outcome = cx
                .background_executor()
                .spawn(async move { search(&query) })
                .await;
            this.update(cx, |this, cx| {
                if this.probe_generation != generation || this.search_down_at.is_none() {
                    // A search by the user settled it meanwhile.
                    return;
                }
                match outcome {
                    // The service is up, even if it refused this search.
                    Ok(_) | Err(api::SearchError::Failed(_)) => {
                        log::error("Search answers again");
                        this.set_search_down(false, cx);
                        let from_seeds = this.notice.is_some()
                            && matches!(this.status, Status::Ready)
                            && this.view != View::Saved
                            && !this.active_query.is_empty();
                        if from_seeds {
                            this.run_query(this.active_query.clone(), false, cx);
                        }
                    }
                    Err(api::SearchError::Down(_)) => {
                        this.probe_wait = (this.probe_wait * 2).min(PROBE_LONGEST);
                        this.plan_probe(cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Asks the search service, and the seed node if the service is down.
    /// Returns the results with a notice when they came from the fallback,
    /// or `None` when request `generation` has been superseded: a late answer
    /// neither changes the outage flag nor asks the fallback.
    async fn answer(
        this: &WeakEntity<Self>,
        query: String,
        generation: u64,
        cx: &mut AsyncApp,
    ) -> Option<Result<(Vec<SearchResult>, Option<FallbackNotice>), SearchFailure>> {
        let current = |this: &WeakEntity<Self>, cx: &mut AsyncApp| {
            this.read_with(cx, |this, _| this.generation == generation)
                .unwrap_or(false)
        };
        let (skip_search, backend, cancel) = this
            .read_with(cx, |this, _| {
                (
                    // While it is down, the background probe asks it.
                    this.search_down_at.is_some(),
                    this.backend.clone(),
                    this.search_cancel.clone(),
                )
            })
            .ok()?;
        let mut search_error = None;
        if !skip_search {
            let search_query = query.clone();
            let outcome = cx
                .background_executor()
                .spawn({
                    let search = backend.search.clone();
                    async move { search(&search_query) }
                })
                .await;
            if !current(this, cx) {
                return None;
            }
            match outcome {
                Ok(results) => {
                    this.update(cx, |this, cx| this.set_search_down(false, cx))
                        .ok();
                    return Some(Ok((results, None)));
                }
                // The service is up but could not answer this search: say
                // why, and don't treat it as an outage.
                Err(api::SearchError::Failed(error)) => {
                    this.update(cx, |this, cx| this.set_search_down(false, cx))
                        .ok();
                    return Some(Err(SearchFailure::Refused(format!("{error:#}"))));
                }
                Err(api::SearchError::Down(error)) => {
                    let error = format!("{error:#}");
                    log::error(format!("Search is down: {error}"));
                    search_error = Some(error);
                    this.update(cx, |this, cx| this.set_search_down(true, cx))
                        .ok();
                }
            }
        }

        let seed = api::seed_host();
        if !api::fallback_can_answer(&query) {
            return Some(Err(SearchFailure::ReposOnly {
                down: search_error,
                seed,
            }));
        }

        let answer = match cx
            .background_executor()
            .spawn({
                let fallback = backend.fallback.clone();
                let fallback_query = query.clone();
                async move { fallback(&fallback_query, &cancel) }
            })
            .await
        {
            Ok(answer) => answer,
            Err(_) if !current(this, cx) => return None,
            Err(error) => {
                log::error(format!("The fallback did not answer: {error:#}"));
                return Some(Err(SearchFailure::NoAnswer {
                    down: search_error,
                    detail: format!("{error:#}"),
                }));
            }
        };

        this.update(cx, |this, _| this.fallback_node = Some(answer.node.clone()))
            .ok();
        let notice = FallbackNotice {
            node: answer.node,
            capped: answer.more.then_some(answer.results.len()),
        };
        Some(Ok((answer.results, Some(notice))))
    }

    fn set_view(&mut self, view: View, cx: &mut Context<Self>) {
        let from = self.view;
        if from == View::Search && view != View::Search {
            self.search_snapshot = self.take_search_snapshot(cx);
        }
        self.view = view;
        self.update_placeholder(cx);
        self.filter = None;
        self.selected = None;
        self.sort_menu = false;
        self.seed_list = None;
        // Results from another view would mislead if the next load fails.
        self.set_results(Vec::new());
        self.stale = None;
        match view {
            View::Search if from != View::Search && self.search_snapshot.is_some() => {
                if let Some(snapshot) = self.search_snapshot.take() {
                    self.restore_search(snapshot, cx);
                }
            }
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
                self.next_generation();
                self.set_results(self.saved.sorted());
                self.status = Status::Ready;
                self.elapsed = None;
                self.notice = None;
                self.active_query.clear();
                // What rad-meta or another window saved meanwhile shows up.
                self.reload_saved(cx);
            }
            View::MostSeeded | View::Featured => {
                self.input.update(cx, |input, cx| input.set_content("", cx));
                self.load_seed_list(cx);
            }
        }
        // Dates for Recently updated are fetched in Most seeded only: leaving
        // it stops them.
        self.fetch_dates(cx);
        cx.notify();
    }

    /// Asks the seed nodes for the Most seeded or the Featured list, the
    /// same way whether or not the search service is up.
    fn load_seed_list(&mut self, cx: &mut Context<Self>) {
        let view = self.view;
        let fetch = match view {
            View::MostSeeded => self.backend.most_seeded.clone(),
            View::Featured => self.backend.featured.clone(),
            _ => return,
        };
        let generation = self.next_generation();
        self.status = Status::Loading;
        self.elapsed = None;
        // The fallback's notice is about searches, not these lists.
        self.notice = None;
        self.active_query.clear();
        self.fetch_dates(cx);
        let cancel = self.search_cancel.clone();
        cx.spawn(async move |this, cx| {
            let started = Instant::now();
            let outcome = cx
                .background_executor()
                .spawn(async move { fetch(&cancel) })
                .await;
            this.update(cx, |this, cx| {
                if this.generation != generation || this.view != view {
                    return;
                }
                match outcome {
                    Ok(list) => {
                        let open = this.selected_result().map(SearchResult::index_key);
                        this.set_results(list.results);
                        this.selected = open.and_then(|key| {
                            this.results
                                .iter()
                                .position(|result| result.index_key() == key)
                        });
                        this.seed_list = Some(SeedListInfo {
                            node: list.node,
                            ordered: list.ordered,
                        });
                        this.stale = None;
                        this.status = Status::Ready;
                        this.elapsed = Some(started.elapsed());
                        this.fetch_dates(cx);
                    }
                    Err(error) if api::was_cancelled(&error) => {}
                    Err(error) => {
                        log::error(format!("No seed node gave the list: {error:#}"));
                        let failure = SearchFailure::SeedList(format!("{error:#}"));
                        if this.results.is_empty() {
                            this.status = Status::Failed(failure);
                        } else {
                            this.stale = Some(failure);
                            this.status = Status::Ready;
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    // --- Sorting ---

    /// The sort in use in `view`: the one chosen there, or its default.
    fn sort_of(&self, view: View) -> Sort {
        match self.sorts.iter().find(|(chosen_in, _)| *chosen_in == view) {
            Some((_, sort)) => *sort,
            None if view == View::MostSeeded => Sort::Seeders,
            None => Sort::Default,
        }
    }

    fn sort(&self) -> Sort {
        self.sort_of(self.view)
    }

    /// The sorts the list on screen offers: its own order, the counts that
    /// some result in it carries, the name, and in Most seeded the last
    /// commit. The sort in use is always offered.
    fn sort_choices(&self) -> Vec<Sort> {
        let repos = || {
            self.results.iter().filter_map(|result| match result {
                SearchResult::Repo(repo) => Some(repo),
                _ => None,
            })
        };
        let mut choices = Vec::new();
        if self.view == View::MostSeeded {
            choices.extend([Sort::Seeders, Sort::Updated]);
        } else {
            choices.push(Sort::Default);
            if repos().any(|repo| repo.seeding.is_some()) {
                choices.push(Sort::Seeders);
            }
        }
        if repos().any(|repo| repo.issues.is_some()) {
            choices.push(Sort::Issues);
        }
        if repos().any(|repo| repo.patches.is_some()) {
            choices.push(Sort::Patches);
        }
        let current = self.sort();
        if !choices.contains(&current) {
            choices.push(current);
        }
        choices.push(Sort::Name);
        choices.truncate(SORT_CHOICES);
        choices
    }

    /// Orders the list on screen by `sort`, and remembers it for this view.
    /// Nothing is asked for, except the dates Recently updated needs. The
    /// selected result stays selected, and in view.
    fn set_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        let view = self.view;
        self.sorts.retain(|(chosen_in, _)| *chosen_in != view);
        self.sorts.push((view, sort));
        self.list_smooth.stop();
        self.fetch_dates(cx);
        if let Some(selected) = self.selected
            && let Some(position) = self.visible(cx).iter().position(|ix| *ix == selected)
        {
            self.scroll
                .scroll_to_item(position, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Orders `visible`, indices into `results` in their order, by `sort`.
    /// Ties keep their order, and results without the value sorted by come
    /// last, in their order.
    fn sort_visible(&self, visible: &mut [usize], sort: Sort) {
        let repo = |ix: usize| match &self.results[ix] {
            SearchResult::Repo(repo) => Some(repo),
            _ => None,
        };
        // Highest first, then those without a value.
        let highest = |value: Option<i64>| (value.is_none(), std::cmp::Reverse(value));
        match sort {
            Sort::Default => {}
            Sort::Seeders => {
                visible.sort_by_key(|ix| highest(repo(*ix).and_then(|r| r.seeding).map(i64::from)))
            }
            Sort::Issues => {
                visible.sort_by_key(|ix| highest(repo(*ix).and_then(|r| r.issues).map(i64::from)))
            }
            Sort::Patches => {
                visible.sort_by_key(|ix| highest(repo(*ix).and_then(|r| r.patches).map(i64::from)))
            }
            Sort::Name => visible.sort_by_cached_key(|ix| self.results[*ix].title().to_lowercase()),
            // Until every date is in, the list stays most seeded first, so
            // it doesn't jump with each answer.
            Sort::Updated if self.dates_loading => {}
            Sort::Updated => visible.sort_by_key(|ix| highest(self.commit_date(*ix))),
        }
    }

    /// The last commit time of result `ix`, when it is one of the first
    /// `DATED` and its date is in.
    fn commit_date(&self, ix: usize) -> Option<i64> {
        if ix >= DATED {
            return None;
        }
        self.commit_dates
            .get(self.results.get(ix)?.rid())
            .and_then(|date| date.time)
    }

    /// In Most seeded sorted by Recently updated, fetches the last commit
    /// date of each of the first `DATED` repositories that has none from the
    /// last day, one request at a time. Anywhere else it stops a fetch that
    /// is running. A date that failed is asked for again the next time.
    fn fetch_dates(&mut self, cx: &mut Context<Self>) {
        self.dates_cancel.cancel();
        self.dates_cancel = api::Cancel::default();
        let was_loading = std::mem::take(&mut self.dates_loading);
        let wanted = self.view == View::MostSeeded
            && self.sort() == Sort::Updated
            && matches!(self.status, Status::Ready);
        if !wanted {
            if was_loading {
                self.dates_version += 1;
            }
            return;
        }
        let now = cx.background_executor().now();
        let missing: Vec<String> = self
            .results
            .iter()
            .take(DATED)
            .map(|result| result.rid().to_string())
            .filter(|rid| {
                self.commit_dates
                    .get(rid)
                    .is_none_or(|date| now.saturating_duration_since(date.fetched) >= DATE_KEPT_FOR)
            })
            .collect();
        self.dates_version += 1;
        if missing.is_empty() {
            return;
        }
        self.dates_loading = true;
        let cancel = self.dates_cancel.clone();
        let last_commit = self.backend.last_commit.clone();
        cx.spawn(async move |this, cx| {
            for rid in missing {
                if cancel.is_cancelled() {
                    return;
                }
                let outcome = cx
                    .background_executor()
                    .spawn({
                        let (rid, cancel, last_commit) =
                            (rid.clone(), cancel.clone(), last_commit.clone());
                        async move { last_commit(&rid, &cancel) }
                    })
                    .await;
                let go_on = this
                    .update(cx, |this, cx| {
                        if cancel.is_cancelled() {
                            return false;
                        }
                        match outcome {
                            Ok(time) => {
                                let fetched = cx.background_executor().now();
                                this.commit_dates
                                    .insert(rid.clone(), CommitDate { time, fetched });
                            }
                            Err(error) if api::was_cancelled(&error) => return false,
                            Err(error) => log::error(format!(
                                "Could not load the last commit of {rid}: {error:#}"
                            )),
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !go_on {
                    return;
                }
            }
            this.update(cx, |this, cx| {
                if !cancel.is_cancelled() {
                    this.dates_loading = false;
                    this.dates_version += 1;
                    this.list_smooth.stop();
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Closes the sort list and gives the keyboard back to its button.
    fn close_sort_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sort_menu = false;
        window.focus(&self.sort_button, cx);
        cx.notify();
    }

    /// Up and Down move between the sorts while one has the keyboard.
    /// Returns false when none has it.
    fn move_in_sort_menu(&mut self, step: isize, window: &mut Window, cx: &mut App) -> bool {
        if !self.sort_menu {
            return false;
        }
        let count = self.sort_choices().len().min(self.sort_items.len());
        let Some(current) = self.sort_items[..count]
            .iter()
            .position(|item| item.is_focused(window))
        else {
            return false;
        };
        let next = (current as isize + step).rem_euclid(count as isize) as usize;
        window.focus(&self.sort_items[next], cx);
        true
    }

    /// The button at the right of the list's toolbar that opens the sorts.
    fn render_sort_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if self.results.is_empty() || !matches!(self.status, Status::Ready | Status::Loading) {
            return None;
        }
        let label = self.sort().label(self.view);
        Some(
            div()
                .id("sort")
                .debug_selector(|| "sort".to_string())
                .track_focus(&self.sort_button)
                .control(Role::Button, t!("sort.spoken", sort = label))
                .aria_expanded(self.sort_menu)
                .min_w_0()
                .flex()
                .items_center()
                .gap_1()
                .px(px(6.))
                .h(px(24.))
                .rounded_md()
                .cursor_pointer()
                .text_xs()
                .text_color(theme::text_dim())
                .hover(|style| style.bg(theme::hover()).text_color(theme::text()))
                .child(icon("icons/sort.svg", 13., theme::text_dim()))
                .child(div().min_w_0().truncate().child(label))
                .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                    this.sort_menu = !this.sort_menu;
                    // Opened from the keyboard, the list takes the keyboard,
                    // on the sort in use.
                    if this.sort_menu && matches!(event, ClickEvent::Keyboard(_)) {
                        let current = this
                            .sort_choices()
                            .iter()
                            .position(|sort| *sort == this.sort())
                            .unwrap_or(0);
                        window.focus(&this.sort_items[current], cx);
                    }
                    cx.notify();
                })),
        )
    }

    /// The sorts, under the toolbar while the list is open.
    fn render_sort_menu(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.sort_menu {
            return None;
        }
        let current = self.sort();
        let view = self.view;
        Some(
            div()
                .id("sort-menu")
                .role(Role::Menu)
                .aria_label(t!("sort.menu"))
                .mx_3()
                .mt_2()
                .p_1()
                .flex()
                .flex_col()
                .rounded_lg()
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .children(
                    self.sort_choices()
                        .into_iter()
                        .enumerate()
                        .map(|(ix, sort)| {
                            let chosen = sort == current;
                            div()
                                .id(("sort-item", ix))
                                .debug_selector(move || {
                                    format!("sort-{}", format!("{sort:?}").to_lowercase())
                                })
                                .track_focus(&self.sort_items[ix])
                                .control(Role::MenuItemRadio, sort.label(view))
                                .aria_toggled(if chosen {
                                    gpui::Toggled::True
                                } else {
                                    gpui::Toggled::False
                                })
                                .flex()
                                .items_center()
                                .gap_2()
                                .px_2()
                                .h(px(28.))
                                .rounded_md()
                                .cursor_pointer()
                                .text_sm()
                                .when(chosen, |el| el.bg(theme::selected()))
                                .when(!chosen, |el| el.hover(|style| style.bg(theme::hover())))
                                .child(div().w(px(14.)).when(chosen, |el| {
                                    el.child(icon("icons/check.svg", 13., theme::accent()))
                                }))
                                .child(sort.label(view))
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    this.sort_menu = false;
                                    this.set_sort(sort, cx);
                                    window.focus(&this.sort_button, cx);
                                }))
                        }),
                ),
        )
    }

    /// The Search view's text, results, selection, tab, scroll and notice,
    /// taken as it is left. Nothing is kept of an empty search.
    fn take_search_snapshot(&mut self, cx: &mut Context<Self>) -> Option<SearchSnapshot> {
        let text = self.input.read(cx).content().to_string();
        if text.trim().is_empty() && self.results.is_empty() {
            return None;
        }
        Some(SearchSnapshot {
            text,
            results: std::mem::take(&mut self.results),
            ready: matches!(self.status, Status::Ready),
            selected: self.selected,
            filter: self.filter,
            active_query: self.active_query.clone(),
            results_query: self.results_query.clone(),
            stale: self.stale.clone(),
            elapsed: self.elapsed,
            notice: self.notice.clone(),
            fallback_node: self.fallback_node.clone(),
            scroll: {
                self.list_smooth.stop();
                std::mem::replace(&mut self.scroll, UniformListScrollHandle::new())
            },
            taken: Instant::now(),
        })
    }

    /// Puts the Search view back as it was left. A search that had its
    /// answer, left a short while ago, is shown without asking again; any
    /// other is shown and asked again.
    fn restore_search(&mut self, snapshot: SearchSnapshot, cx: &mut Context<Self>) {
        // Whatever the other view was loading is no longer wanted.
        self.next_generation();
        self.skip_input_change = true;
        self.input
            .update(cx, |input, cx| input.set_content(&snapshot.text, cx));
        self.set_results(snapshot.results);
        self.selected = snapshot.selected;
        self.filter = snapshot.filter;
        self.active_query = snapshot.active_query;
        self.results_query = snapshot.results_query;
        self.stale = snapshot.stale;
        self.elapsed = snapshot.elapsed;
        self.notice = snapshot.notice;
        self.fallback_node = snapshot.fallback_node;
        self.scroll = snapshot.scroll;
        self.status = Status::Ready;
        let query = snapshot.text.trim().to_string();
        if query.is_empty() {
            self.clear_results(cx);
        } else if !snapshot.ready || snapshot.taken.elapsed() >= SEARCH_KEPT_FOR {
            self.run_query(query, false, cx);
        }
    }

    /// The kinds the Latest section can show right now. While the search
    /// service is down, only repositories can be listed.
    fn listable_kinds(&self) -> Vec<Kind> {
        if self.search_down_at.is_some() {
            vec![Kind::Repo]
        } else {
            Kind::ALL.to_vec()
        }
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        // These lists don't use the search service.
        if self.view.is_seed_list() {
            self.load_seed_list(cx);
            return;
        }
        // Asking by hand always tries the search service again, even inside
        // the pause that follows a failure.
        self.search_down_at = None;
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

    /// Replaces the results, and drops what was worked out from the old ones.
    fn set_results(&mut self, results: Vec<SearchResult>) {
        self.results = results;
        self.repo_names = self
            .results
            .iter()
            .filter_map(|result| match result {
                SearchResult::Repo(repo) => Some((repo.rid.clone(), repo.name.clone()?)),
                _ => None,
            })
            .collect();
        self.results_version += 1;
        self.list_smooth.stop();
        self.rows.clear();
        self.listing.replace(None);
    }

    /// Which results pass the text filter and the tab, with the tabs' counts.
    /// Worked out in one pass, and again only when the results, the filter
    /// text or the tab change.
    fn listing(&self, cx: &App) -> (Rc<Vec<usize>>, [usize; 4]) {
        let text = self.local_filter_text(cx);
        let sort = self.sort();
        if let Some(listing) = &*self.listing.borrow()
            && listing.results_version == self.results_version
            && listing.filter == self.filter
            && listing.text == text
            && listing.sort == sort
            && listing.dates_version == self.dates_version
        {
            return (listing.visible.clone(), listing.counts);
        }
        let mut visible = Vec::new();
        let mut counts = [0; 4];
        for (ix, result) in self.results.iter().enumerate() {
            if !result.matches_text(&text) {
                continue;
            }
            counts[0] += 1;
            counts[kind_slot(result.kind())] += 1;
            if self.filter.is_none_or(|kind| result.kind() == kind) {
                visible.push(ix);
            }
        }
        self.sort_visible(&mut visible, sort);
        let visible = Rc::new(visible);
        self.listing.replace(Some(Listing {
            results_version: self.results_version,
            filter: self.filter,
            text,
            sort,
            dates_version: self.dates_version,
            visible: visible.clone(),
            counts,
        }));
        (visible, counts)
    }

    /// Indices into `results` that pass the text filter and the kind tab,
    /// in order.
    fn visible(&self, cx: &App) -> Rc<Vec<usize>> {
        self.listing(cx).0
    }

    /// How many results a tab holds: `None` is All.
    fn count(&self, kind: Option<Kind>, cx: &App) -> usize {
        self.listing(cx).1[kind.map_or(0, kind_slot)]
    }

    /// The text of result `ix`'s row, made the first time it is needed.
    fn row_text(&mut self, ix: usize) -> Rc<RowText> {
        let lang = i18n::current();
        if lang != self.rows_lang {
            // Kinds, issue numbers and dates are translated.
            self.rows.clear();
            self.rows_lang = lang;
        }
        if self.rows.len() != self.results.len() {
            self.rows.resize(self.results.len(), None);
        }
        if let Some(row) = &self.rows[ix] {
            return row.clone();
        }
        let result = &self.results[ix];
        let repo = match result {
            SearchResult::Repo(_) => None,
            _ => self.repo_name(result.rid()),
        };
        let row = Rc::new(RowText::new(result, repo.as_deref()));
        self.rows[ix] = Some(row.clone());
        row
    }

    /// The name of repository `rid`, when Radar knows it: from a repository
    /// in the list, or from the seed node's answer about it.
    fn repo_name(&self, rid: &str) -> Option<String> {
        self.repo_names
            .get(rid)
            .cloned()
            .or_else(|| match self.details.get(rid) {
                Some(DetailState::Ready(detail)) => detail.name.clone(),
                _ => None,
            })
    }

    /// Issue and patch rows of repository `rid` are made again, to name it.
    fn forget_rows_of(&mut self, rid: &str) {
        for (row, result) in self.rows.iter_mut().zip(&self.results) {
            if result.rid() == rid && result.kind() != Kind::Repo {
                *row = None;
            }
        }
    }

    /// Opens the repository an issue or patch belongs to: selects it when
    /// the list has it, and otherwise searches for it by name (or by RID
    /// when the name is not known) and opens it from the answer.
    fn show_repository(&mut self, rid: String, cx: &mut Context<Self>) {
        let listed = self
            .results
            .iter()
            .position(|result| matches!(result, SearchResult::Repo(repo) if repo.rid == rid));
        if let Some(ix) = listed {
            self.open_listed(ix, cx);
            return;
        }
        let query = self.repo_name(&rid).unwrap_or_else(|| rid.clone());
        // The new search takes the place of one kept for later.
        self.search_snapshot = None;
        self.input
            .update(cx, |input, cx| input.set_content(&query, cx));
        if self.view == View::Search {
            self.run_query(query, false, cx);
        } else {
            self.set_view(View::Search, cx);
        }
        self.open_on_answer = Some((self.generation, rid));
    }

    /// Selects result `ix`, showing it if the tab hid it, and scrolls to it.
    fn open_listed(&mut self, ix: usize, cx: &mut Context<Self>) {
        let kind = self.results[ix].kind();
        if self.filter.is_some_and(|filter| filter != kind) {
            self.filter = None;
        }
        self.selected = Some(ix);
        if let Some(position) = self.visible(cx).iter().position(|shown| *shown == ix) {
            self.scroll.scroll_to_item(position, ScrollStrategy::Top);
        }
        cx.notify();
    }

    fn move_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        let visible = self.visible(cx);
        if visible.is_empty() {
            return;
        }
        let current = self
            .selected
            .and_then(|selected| visible.iter().position(|shown| *shown == selected));
        let next = match current {
            Some(position) => {
                (position as isize + step).clamp(0, visible.len() as isize - 1) as usize
            }
            None if step < 0 => visible.len() - 1,
            None => 0,
        };
        self.selected = Some(visible[next]);
        if !self.reveal_smoothly(next, visible.len(), cx) {
            self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        }
        cx.notify();
    }

    /// Whether scrolling glides just now: not when turned off, nor when
    /// less motion is asked for (`motion::reduced`, set at start).
    fn smooth_on(&self, cx: &App) -> bool {
        self.smooth && !cx.reduce_motion()
    }

    /// Glides the list to bring row `ix` of `count` into view, the way
    /// `scroll_to_item` would jump it there. False when it can't: gliding
    /// is off, or the list has not been laid out yet.
    fn reveal_smoothly(&mut self, ix: usize, count: usize, cx: &mut Context<Self>) -> bool {
        if !self.smooth_on(cx) || count == 0 {
            return false;
        }
        let (handle, size) = {
            let state = self.scroll.0.borrow();
            (state.base_handle.clone(), state.last_item_size)
        };
        let Some(size) = size.filter(|size| size.contents.height > px(0.)) else {
            return false;
        };
        let row = size.contents.height / count as f32;
        let at = handle.offset().y;
        let from = self.list_smooth.target().unwrap_or(at);
        let to = smooth_scroll::reveal(from, ix, count, row, size.item.height);
        if to != from {
            let lowest = -handle.max_offset().y;
            let now = cx.background_executor().now();
            self.list_smooth.glide(at, to, lowest, now);
        }
        true
    }

    /// A wheel or touchpad event over the list (`list`) or the pane, after
    /// gpui's own handler has moved it: a wheel notch glides instead.
    fn wheel(&mut self, list: bool, event: &gpui::ScrollEvent, cx: &mut Context<Self>) {
        // A touchpad sends exact distances, and follows the fingers as it is.
        let notch = !event.delta.precise() && self.smooth_on(cx);
        let now = cx.background_executor().now();
        let (pane_from, list_from) = self.wheel_from.get();
        let started = if list {
            let handle = self.scroll.0.borrow().base_handle.clone();
            self.list_smooth.on_wheel(&handle, list_from, notch, now)
        } else {
            self.pane_smooth
                .on_wheel(&self.detail_scroll, pane_from, notch, now)
        };
        if started {
            cx.notify();
        }
    }

    /// Notes where the pane and the list are when a wheel or touchpad event
    /// comes, before gpui's own handlers move them (this runs first, in the
    /// capture phase), so a notch can be taken back and glided instead.
    fn wheel_watch(&self) -> impl IntoElement {
        let pane = self.detail_scroll.clone();
        let list = self.scroll.0.borrow().base_handle.clone();
        let from = self.wheel_from.clone();
        gpui::canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                window.on_mouse_event(move |_: &gpui::ScrollEvent, phase, _, _| {
                    if phase == gpui::DispatchPhase::Capture {
                        from.set((pane.offset().y, list.offset().y));
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    /// Moves the gliding views on a frame, and asks for the next frame only
    /// while one still moves.
    fn step_glides(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.pane_smooth.is_moving() && !self.list_smooth.is_moving() {
            return;
        }
        let now = cx.background_executor().now();
        let list = self.scroll.0.borrow().base_handle.clone();
        let pane = self.pane_smooth.step_handle(&self.detail_scroll, now);
        let list = self.list_smooth.step_handle(&list, now);
        if pane || list {
            window.request_animation_frame();
        }
    }

    /// Moves the reading pane by a page, or to its top or end.
    fn scroll_pane(&mut self, how: PaneScroll, cx: &mut Context<Self>) {
        // The settings panel keeps the keys while it is open.
        if self.selected_result().is_none() || self.settings_open {
            return;
        }
        let handle = &self.detail_scroll;
        let offset = handle.offset();
        let most = handle.max_offset().y.max(px(0.));
        let page = (handle.bounds().size.height - px(PAGE_OVERLAP)).max(px(PAGE_OVERLAP));
        // Pages in a row add up while the pane glides.
        let from = self.pane_smooth.target().unwrap_or(offset.y);
        let y = match how {
            PaneScroll::PageDown => from - page,
            PaneScroll::PageUp => from + page,
            PaneScroll::Top => px(0.),
            PaneScroll::End => -most,
        }
        .clamp(-most, px(0.));
        if self.smooth_on(cx) {
            let now = cx.background_executor().now();
            self.pane_smooth.glide(offset.y, y, -most, now);
        } else {
            handle.set_offset(gpui::point(offset.x, y));
        }
        self.pane_end = matches!(how, PaneScroll::End).then_some(y);
        cx.notify();
    }

    /// A long README is laid out as it comes into view, so the pane grows
    /// after End: it stays at the end until it is scrolled another way.
    fn keep_pane_at_end(&mut self) {
        let Some(at) = self.pane_end else {
            return;
        };
        if self.pane_smooth.target() == Some(at) {
            // Still gliding to the end, which may have moved on.
            let end = -self.detail_scroll.max_offset().y.max(px(0.));
            if end != at {
                self.pane_smooth.retarget(end);
                self.pane_end = Some(end);
            }
            return;
        }
        let offset = self.detail_scroll.offset();
        if offset.y != at {
            // Scrolled by the wheel or a key since.
            self.pane_end = None;
            return;
        }
        let end = -self.detail_scroll.max_offset().y.max(px(0.));
        if end != at {
            self.detail_scroll.set_offset(gpui::point(offset.x, end));
            self.pane_end = Some(end);
        }
    }

    /// Space scrolls the reading pane when the pane, the results list or
    /// nothing in particular has the keyboard. On a button it presses the
    /// button instead.
    fn space_scroll(&mut self, how: PaneScroll, window: &mut Window, cx: &mut Context<Self>) {
        let scrolls = match window.focused(cx) {
            None => true,
            Some(focused) => {
                focused == self.focus || focused == self.detail_focus || focused == self.list_focus
            }
        };
        if scrolls {
            self.scroll_pane(how, cx);
        } else {
            cx.propagate();
        }
    }

    fn selected_result(&self) -> Option<&SearchResult> {
        self.selected.and_then(|ix| self.results.get(ix))
    }

    fn toggle_saved(&mut self, cx: &mut Context<Self>) {
        let Some(result) = self.selected_result().cloned() else {
            return;
        };
        // The state the user sees decides: Save saves and Remove removes,
        // whatever another window or rad-meta wrote meanwhile.
        let save = !self.saved.contains(&result);
        // In Saved, a removed row leaves the list at once; Undo puts it back
        // where it was.
        let at = if !save && self.view == View::Saved {
            self.take_saved_row(&result)
        } else {
            None
        };
        self.set_saved(result.clone(), save, at, cx);
        if save {
            self.show_toast(t!("save.saved"), cx)
        } else {
            self.show_undo(t!("save.removed"), result, at, cx)
        }
    }

    /// Takes a result's row out of the Saved list, and says where it was.
    fn take_saved_row(&mut self, result: &SearchResult) -> Option<usize> {
        let key = result.index_key();
        let at = self
            .results
            .iter()
            .position(|shown| shown.index_key() == key)?;
        let mut results = std::mem::take(&mut self.results);
        results.remove(at);
        self.set_results(results);
        // Nothing is selected after it, so a second key press can't remove
        // the next row by surprise.
        self.selected = None;
        Some(at)
    }

    /// Puts a row back in the Saved list where it was, selected.
    fn put_back_saved_row(&mut self, result: SearchResult, at: usize) {
        let key = result.index_key();
        if self.results.iter().any(|shown| shown.index_key() == key) {
            return;
        }
        let mut results = std::mem::take(&mut self.results);
        let at = at.min(results.len());
        results.insert(at, result);
        self.set_results(results);
        self.selected = Some(at);
    }

    /// Makes a result saved or not. The mark changes at once; the file is
    /// read again, only this change is applied, and it is written off the
    /// interface thread, so what another program saved is kept and a file
    /// Radar can't read is never written over. If that fails the mark goes
    /// back, and a row taken out of Saved (from `at`) comes back.
    fn set_saved(
        &mut self,
        result: SearchResult,
        save: bool,
        at: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.saved.set(&result, save);
        cx.notify();
        self.save_generation += 1;
        let generation = self.save_generation;
        let path = self.backend.index_path.clone();
        self.after_saves(cx, async move |this, cx| {
            let outcome = cx
                .background_spawn({
                    let result = result.clone();
                    async move { LocalIndex::set_in_file(&path, &result, save) }
                })
                .await;
            this.update(cx, |this, cx| match outcome {
                // The file as it is now, with what other programs saved.
                // A later change still being written would be undone by it.
                Ok(index) if this.save_generation == generation => {
                    this.saved = index;
                    cx.notify();
                }
                Ok(_) => {}
                Err(error) => {
                    this.saved.set(&result, !save);
                    if let (Some(at), View::Saved) = (at, this.view) {
                        this.put_back_saved_row(result.clone(), at);
                    }
                    let message = t!("save.failed", error = format!("{error:#}"));
                    log::error(&message);
                    this.show_error(message, cx)
                }
            })
            .ok();
        });
    }

    /// Runs `job` once the reads and writes of the index asked for before
    /// it are done. They go one after another, in the order they were asked.
    fn after_saves(
        &mut self,
        cx: &mut Context<Self>,
        job: impl AsyncFnOnce(WeakEntity<Self>, &mut AsyncApp) + 'static,
    ) {
        let previous = self.pending_save.take();
        self.pending_save = Some(cx.spawn(async move |this, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            job(this, cx).await;
        }));
    }

    /// Reads the saved index again, off the interface thread, so what
    /// rad-meta or another window saved shows up. A file that can't be read
    /// leaves the list as it is and says why.
    fn reload_saved(&mut self, cx: &mut Context<Self>) {
        let path = self.backend.index_path.clone();
        let generation = self.save_generation;
        self.after_saves(cx, async move |this, cx| {
            let (index, warning) = cx
                .background_spawn(async move { LocalIndex::open(&path) })
                .await;
            this.update(cx, |this, cx| {
                if let Some(warning) = warning {
                    log::error(&warning);
                    this.show_error(warning, cx);
                    return;
                }
                // A Save or Remove made meanwhile is still being written:
                // its own answer brings the file in.
                if this.save_generation != generation {
                    return;
                }
                this.saved = index;
                if this.view == View::Saved {
                    let open = this.selected_result().map(SearchResult::index_key);
                    this.set_results(this.saved.sorted());
                    this.selected = open.and_then(|key| {
                        this.results
                            .iter()
                            .position(|result| result.index_key() == key)
                    });
                }
                cx.notify();
            })
            .ok();
        });
    }

    /// Writes what a seed node now says about a saved repository into its
    /// entry, when that differs from what the file holds.
    fn refresh_saved(&mut self, rid: &str, detail: &api::RepoDetail, cx: &mut Context<Self>) {
        let fresh = api::Fresh::of(detail);
        if fresh.is_empty() || !self.saved.is_stale(rid, &fresh) {
            // Not saved, or nothing new.
            return;
        }
        let path = self.backend.index_path.clone();
        let generation = self.save_generation;
        let rid = rid.to_string();
        self.after_saves(cx, async move |this, cx| {
            let outcome = cx
                .background_spawn({
                    let rid = rid.clone();
                    async move { LocalIndex::refresh_in_file(&path, &rid, &fresh) }
                })
                .await;
            this.update(cx, |this, cx| match outcome {
                Ok(index) if this.save_generation == generation => {
                    this.saved = index;
                    // A row in Saved shows the new name and description.
                    if this.view == View::Saved
                        && let Some(fresh) = this.saved.entries.get(&rid).cloned()
                        && let Some(at) = this
                            .results
                            .iter()
                            .position(|shown| shown.kind() == Kind::Repo && shown.rid() == rid)
                    {
                        let mut results = std::mem::take(&mut this.results);
                        results[at] = fresh;
                        this.set_results(results);
                    }
                    cx.notify();
                }
                Ok(_) => {}
                // The pane still shows what the node said; only the file
                // stays behind. Nothing the user asked for failed.
                Err(error) => log::error(format!(
                    "Could not bring a saved repository up to date: {error:#}"
                )),
            })
            .ok();
        });
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(url) = self.selected_link() {
            cx.open_url(&url);
        }
    }

    /// The selected result's page in the web app, through the node that
    /// answered for its repository.
    fn selected_link(&self) -> Option<String> {
        let result = self.selected_result()?;
        let detail_node = match self.details.get(result.rid()) {
            Some(DetailState::Ready(detail)) => detail.node.as_deref(),
            _ => None,
        };
        // The node that gave the results on screen, while they came from
        // one.
        let results_node = if self.view.is_seed_list() {
            self.seed_list.as_ref().map(|list| list.node.as_str())
        } else {
            self.fallback_node
                .as_deref()
                .filter(|_| self.notice.is_some() && self.view != View::Saved)
        };
        let node = api::link_node(detail_node, results_node, api::first_seed_host);
        Some(result.url_on(&node))
    }

    fn copy(&mut self, text: String, what: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.show_toast(t!("copy.done", what = what), cx);
    }

    /// Says that Radar closed unexpectedly last time, and where the log is.
    pub fn say_closed_unexpectedly(&mut self, log: &std::path::Path, cx: &mut Context<Self>) {
        let message = t!("crash.last_time", log = log.display().to_string());
        self.show_error(message, cx);
    }

    fn show_toast(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.set_toast(message.into(), ToastAction::None, Some(TOAST_TIME), cx);
    }

    /// A problem: it stays until it is closed, with its button or Esc.
    fn show_error(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.set_toast(message.into(), ToastAction::Close, None, cx);
    }

    /// A removal, with Undo, long enough to reach it.
    fn show_undo(
        &mut self,
        message: impl Into<SharedString>,
        result: SearchResult,
        at: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.set_toast(
            message.into(),
            ToastAction::Undo { result, at },
            Some(UNDO_TIME),
            cx,
        );
    }

    fn set_toast(
        &mut self,
        message: SharedString,
        action: ToastAction,
        time: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        self.toast_generation += 1;
        self.toast = Some(message);
        self.toast_action = action;
        cx.notify();
        if let Some(time) = time {
            self.hide_toast_after(time, cx);
        }
    }

    /// Hides the toast after `time`, unless another took its place. While
    /// one of its buttons has the keyboard it stays a while longer.
    fn hide_toast_after(&mut self, time: Duration, cx: &mut Context<Self>) {
        let generation = self.toast_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            this.update(cx, |this, cx| {
                if this.toast_generation != generation {
                    return;
                }
                if this.toast_held {
                    this.hide_toast_after(TOAST_TIME, cx);
                } else {
                    this.dismiss_toast(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn dismiss_toast(&mut self, cx: &mut Context<Self>) {
        self.toast_generation += 1;
        self.toast = None;
        self.toast_action = ToastAction::None;
        cx.notify();
    }

    /// Saves the result the toast says was removed again, back in its place.
    fn undo_removal(&mut self, cx: &mut Context<Self>) {
        let ToastAction::Undo { result, at } = self.toast_action.clone() else {
            return;
        };
        self.dismiss_toast(cx);
        if self.saved.contains(&result) {
            return;
        }
        self.set_saved(result.clone(), true, None, cx);
        if let (Some(at), View::Saved) = (at, self.view) {
            self.put_back_saved_row(result, at);
        }
        self.show_toast(t!("save.saved"), cx);
    }

    // --- Sidebar ---

    fn render_sidebar(&self, cx: &mut Context<Self>) -> Div {
        // A search kept while another view is shown still counts.
        let search_count = match (&self.view, &self.search_snapshot) {
            (View::Search, _) => self.results.len(),
            (_, Some(snapshot)) => snapshot.results.len(),
            _ => 0,
        };
        let has_text = !self.input.read(cx).content().is_empty();
        let clear_name = if self.view == View::Search {
            t!("search.clear")
        } else {
            t!("search.clear_filter")
        };
        div()
            .w(px(SIDEBAR_WIDTH))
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
                        // With text in the box, a button to empty it takes
                        // the place of the shortcut's hint.
                        .map(|el| {
                            if has_text {
                                el.child(
                                    div()
                                        .id("search-clear")
                                        .debug_selector(|| "search-clear".to_string())
                                        .control(Role::Button, clear_name.clone())
                                        .tooltip(tip(clear_name))
                                        .size(px(20.))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_md()
                                        .cursor_pointer()
                                        .hover(|style| style.bg(theme::hover()))
                                        .child(icon("icons/x.svg", 12., theme::text_dim()))
                                        .on_click(cx.listener(
                                            |this, _: &ClickEvent, window, cx| {
                                                this.input.update(cx, |input, cx| {
                                                    input.set_content("", cx)
                                                });
                                                window.focus(&this.input.focus_handle(cx), cx);
                                            },
                                        )),
                                )
                            } else {
                                el.child(key_hint(command_label("k")))
                            }
                        }),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .px_3()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(section_label(t!("nav.discover")))
                    .child(self.nav_item(
                        "nav-search",
                        "icons/search.svg",
                        t!("nav.search"),
                        search_count,
                        View::Search,
                        cx,
                    ))
                    // These two ask a seed node, so they stay while search
                    // is down.
                    .child(self.nav_item(
                        "nav-most-seeded",
                        "icons/seed.svg",
                        t!("nav.most_seeded"),
                        0,
                        View::MostSeeded,
                        cx,
                    ))
                    .child(self.nav_item(
                        "nav-featured",
                        "icons/star.svg",
                        t!("nav.featured"),
                        0,
                        View::Featured,
                        cx,
                    ))
                    .child(section_label(t!("nav.latest")))
                    .children(self.listable_kinds().into_iter().map(|kind| {
                        let id = match kind {
                            Kind::Repo => "nav-repos",
                            Kind::Issue => "nav-issues",
                            Kind::Patch => "nav-patches",
                        };
                        self.nav_item(
                            id,
                            theme::kind_icon(kind),
                            kind.label(),
                            0,
                            View::Latest(kind),
                            cx,
                        )
                    }))
                    .child(section_label(t!("nav.library")))
                    .child(self.nav_item(
                        "nav-saved",
                        "icons/bookmark.svg",
                        t!("nav.saved"),
                        self.saved.entries.len(),
                        View::Saved,
                        cx,
                    )),
            )
            .children(self.render_update(cx))
            .children(self.render_language_menu(cx))
            .child(self.render_sidebar_foot(cx))
    }

    /// The service, the version and the language button.
    fn render_sidebar_foot(&self, cx: &mut Context<Self>) -> Div {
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
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("service")
                            .says(api::search_host())
                            .text_xs()
                            .child(api::search_host()),
                    )
                    .child(
                        div()
                            .debug_selector(|| "version".to_string())
                            .text_size(px(10.))
                            .text_color(theme::text_faint())
                            .child(t!("version", version = updates::CURRENT)),
                    ),
            )
            .child(self.render_language_button(cx))
            .child(self.render_settings_button(cx))
    }

    /// The button in the sidebar's foot that opens the settings.
    fn render_settings_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let name = t!("settings.title");
        div()
            .id("settings-button")
            .debug_selector(|| "settings-button".to_string())
            .track_focus(&self.settings_button)
            .control(Role::Button, name.clone())
            .aria_expanded(self.settings_open)
            .size(px(24.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .hover(|style| style.bg(theme::hover()))
            .child(icon("icons/settings.svg", 14., theme::text_dim()))
            .tooltip(tip(name))
            .on_click(
                cx.listener(|this, _: &ClickEvent, window, cx| this.open_settings(window, cx)),
            )
    }

    /// The settings panel: a dialog over the window. The keyboard stays in
    /// it until Esc or the close button.
    fn render_settings(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let focus = &self.settings_focus;
        let picked_theme = self.overrides.theme.unwrap_or_else(theme::choice);
        let theme_locked = self.overrides.theme.is_some();
        let theme_names = [
            t!("settings.theme_system"),
            t!("settings.theme_light"),
            t!("settings.theme_dark"),
        ];
        let themes = theme::Choice::ALL
            .into_iter()
            .enumerate()
            .map(|(ix, choice)| {
                choice_button(
                    ("settings-theme", ix),
                    format!("theme-{}", choice.code()),
                    &focus.theme[ix],
                    theme_names[ix].clone().into(),
                    choice == picked_theme,
                    theme_locked,
                )
                .when(!theme_locked, |el| {
                    el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.set_theme(choice, window, cx)
                    }))
                })
            });
        let current = i18n::current();
        let languages = i18n::Lang::ALL.into_iter().enumerate().map(|(ix, lang)| {
            choice_button(
                ("settings-language", lang as usize),
                format!("settings-language-{}", lang.code()),
                &focus.language[ix],
                lang.name().into(),
                lang == current,
                false,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.set_language(lang, cx)))
        });
        let updates_on = self.update_check_on && !self.overrides.updates_off;
        let updates_locked = !self.update_check_changeable();
        let updates_name = t!("settings.updates");
        let updates = div()
            .id("settings-updates")
            .debug_selector(|| "settings-updates".to_string())
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .h(px(28.))
            .rounded_md()
            .map(|el| {
                if updates_locked {
                    el.role(Role::CheckBox)
                        .aria_label(updates_name.clone())
                        .opacity(0.5)
                } else {
                    el.track_focus(&focus.updates)
                        .control(Role::CheckBox, updates_name.clone())
                        .cursor_pointer()
                        .hover(|style| style.bg(theme::hover()))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_update_check(!updates_on, cx)
                        }))
                }
            })
            .aria_toggled(if updates_on {
                gpui::Toggled::True
            } else {
                gpui::Toggled::False
            })
            .child(switch(updates_on))
            .child(updates_name);
        let note = |id: &'static str, text: String| {
            div()
                .id(id)
                .says(text.clone())
                .text_xs()
                .text_color(theme::text_faint())
                .child(text)
        };
        let settings = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap_4()
            .child(
                settings_group("settings-theme-group", t!("settings.theme"))
                    .child(div().flex().flex_wrap().gap_2().children(themes))
                    .when_some(self.overrides.theme, |el, choice| {
                        el.child(note(
                            "settings-theme-note",
                            t!(
                                "settings.set_by",
                                name = format!("RADAR_THEME={}", choice.code())
                            ),
                        ))
                    }),
            )
            .child(
                settings_group("settings-language-group", t!("settings.language"))
                    .child(div().flex().flex_wrap().gap_2().children(languages))
                    .when_some(self.overrides.language, |el, lang| {
                        el.child(note(
                            "settings-language-note",
                            t!("settings.language_env", language = lang.name()),
                        ))
                    }),
            )
            .child(
                settings_group("settings-updates-group", t!("settings.updates_title"))
                    .child(updates)
                    .when(self.overrides.updates_off, |el| {
                        el.child(note(
                            "settings-updates-note",
                            t!("settings.set_by", name = "RADAR_UPDATE_CHECK=off"),
                        ))
                    }),
            )
            .when(self.backend.log_dir.is_some(), |el| {
                el.child(
                    settings_group("settings-log-group", t!("settings.log")).child(
                        button(
                            "settings-log",
                            "icons/external.svg",
                            t!("settings.open_log"),
                        )
                        .track_focus(&focus.log)
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.open_log_folder(cx)),
                        ),
                    ),
                )
            });
        let keys = div()
            .w(px(330.))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_1()
            .child(section_title(t!("settings.shortcuts")))
            .children(
                shortcuts()
                    .into_iter()
                    .enumerate()
                    .map(|(ix, (keys, what))| {
                        let keys = shown_keys(keys);
                        div()
                            .id(("settings-shortcut", ix))
                            .says(t!("settings.shortcut_spoken", keys = keys, what = what))
                            .flex()
                            .items_center()
                            .gap_2()
                            .min_h(px(22.))
                            .text_xs()
                            .child(div().w(px(150.)).flex_shrink_0().child(key_hint(keys)))
                            // `min_w_0` lets a long description wrap inside
                            // the panel instead of running past its edge.
                            .child(
                                div()
                                    .debug_selector(move || format!("settings-shortcut-what-{ix}"))
                                    .flex_1()
                                    .min_w_0()
                                    .text_color(theme::text_dim())
                                    .child(what),
                            )
                    }),
            );
        let title = t!("settings.title");
        div()
            .id("settings-backdrop")
            .debug_selector(|| "settings-backdrop".to_string())
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.4))
            .child(
                div()
                    .id("settings")
                    .debug_selector(|| "settings".to_string())
                    .role(Role::Dialog)
                    .aria_label(title.clone())
                    .w(px(820.))
                    .max_h(window.viewport_size().height - px(48.))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .rounded_lg()
                    .bg(theme::bg())
                    .border_1()
                    .border_color(theme::border())
                    .shadow_lg()
                    // A click outside the panel closes it, as Esc does.
                    .on_mouse_down_out(
                        cx.listener(|this, _, window, cx| this.close_settings(window, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_5()
                            .h(px(48.))
                            .flex_shrink_0()
                            .border_b_1()
                            .border_color(theme::border())
                            .child(
                                div()
                                    .id("settings-heading")
                                    .role(Role::Heading)
                                    .aria_level(1)
                                    .aria_label(title.clone())
                                    .flex_1()
                                    .text_size(px(15.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .child(
                                icon_button("settings-close", "icons/x.svg", t!("settings.close"))
                                    .track_focus(&focus.close)
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.close_settings(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_6()
                            .px_5()
                            .py_4()
                            .child(settings)
                            .child(keys),
                    ),
            )
    }

    /// A quiet line above the sidebar's foot when a newer release is out.
    fn render_update(&self, cx: &mut Context<Self>) -> Option<Div> {
        let release = self.update.clone()?;
        let link = |id: &'static str, label: String| {
            div()
                .id(id)
                .debug_selector(move || id.to_string())
                .control(Role::Link, label.clone())
                .rounded_sm()
                .cursor_pointer()
                .child(label)
        };
        let url = release.url.clone();
        Some(
            div()
                .mx_3()
                .mb_2()
                .px_3()
                .py_2()
                .flex()
                .flex_col()
                .gap_1()
                .rounded_lg()
                .bg(theme::accent().opacity(0.1))
                .border_1()
                .border_color(theme::accent().opacity(0.3))
                .text_xs()
                .child(
                    link(
                        "update-available",
                        t!(
                            "update.available",
                            version = release.tag.trim_start_matches('v')
                        ),
                    )
                    .text_color(theme::accent())
                    .hover(|style| style.text_color(theme::text()))
                    .on_click(move |_, _, cx| cx.open_url(&url)),
                )
                .child(
                    link("update-off", t!("update.off"))
                        .text_size(px(10.))
                        .text_color(theme::text_faint())
                        .hover(|style| style.text_color(theme::text()))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.turn_off_update_check(cx)
                        })),
                ),
        )
    }

    fn nav_item(
        &self,
        id: &'static str,
        icon_path: &'static str,
        label: String,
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
        // The Latest views are named in full, so they differ from the tabs.
        let name = match view {
            View::Latest(kind) => latest_name(kind),
            _ => label.to_string(),
        };
        let name = match count {
            0 => name,
            count => t!("count_named", name = name, count = count),
        };
        div()
            .id(id)
            .debug_selector(|| id.to_string())
            .control(Role::Tab, name)
            .aria_selected(active)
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

    fn render_list(&self, visible: &Rc<Vec<usize>>, cx: &mut Context<Self>) -> Div {
        // While a new search loads, the earlier results stay, dimmed.
        let dimmed = matches!(self.status, Status::Loading) && !self.results.is_empty();
        let heading = match self.view {
            View::Search if self.active_query.is_empty() => t!("nav.search"),
            View::Search if self.stale.is_some() || dimmed => {
                t!("list.results_for", query = self.results_query)
            }
            View::Search => t!("list.results_for", query = self.active_query),
            View::Latest(kind) => latest_name(kind),
            View::Saved => t!("nav.saved"),
            View::MostSeeded => match (&self.seed_list, self.sort()) {
                (Some(list), Sort::Updated) => tn!(
                    "list.recent_heading",
                    self.results.len().min(DATED),
                    node = list.node
                ),
                (Some(list), _) => t!("list.most_seeded_on", node = list.node),
                (None, _) => t!("nav.most_seeded"),
            },
            View::Featured => match &self.seed_list {
                Some(list) => t!("list.featured_on", node = list.node),
                None => t!("nav.featured"),
            },
        };
        let dates_in = || {
            self.results
                .iter()
                .take(DATED)
                .filter(|result| self.commit_dates.contains_key(result.rid()))
                .count()
        };
        let summary = match (&self.status, self.elapsed) {
            (Status::Ready, _) if self.dates_loading => t!(
                "list.dates_loading",
                done = dates_in(),
                total = self.results.len().min(DATED)
            ),
            (Status::Ready, Some(elapsed)) => {
                format!("{} · {} ms", visible.len(), elapsed.as_millis())
            }
            (Status::Ready, None) => visible.len().to_string(),
            (Status::Loading, _) => t!("list.searching"),
            _ => String::new(),
        };
        // The order is said when it isn't the list's own.
        let sort = self.sort();
        let sorted_by = (sort != Sort::Default
            && !(self.view == View::MostSeeded && sort == Sort::Seeders))
            .then(|| sort.label(self.view));

        let body: AnyElement = match &self.status {
            Status::Idle => self.render_idle(cx).into_any_element(),
            // The first search has nothing to keep on screen.
            Status::Loading if !dimmed => render_skeleton(cx.reduce_motion()).into_any_element(),
            Status::Failed(failure) => self.render_error(failure.text(), cx).into_any_element(),
            Status::Ready | Status::Loading if visible.is_empty() => {
                let filtered = !self.local_filter_text(cx).is_empty();
                let node = self.seed_list.as_ref().map(|list| list.node.clone());
                let hint = match (self.view, node) {
                    (View::Saved, _) if self.saved.entries.is_empty() => t!("empty.saved"),
                    (View::Search, _) => t!("empty.search"),
                    (View::Featured, Some(node)) if !filtered => {
                        t!("empty.featured", node = node)
                    }
                    (View::MostSeeded, Some(node)) if !filtered => {
                        t!("empty.most_seeded", node = node)
                    }
                    _ => t!("empty.filter"),
                };
                empty_state("icons/search.svg", t!("empty.title"), hint)
                    .when(dimmed, |el| el.opacity(0.5))
                    .into_any_element()
            }
            Status::Ready | Status::Loading => div()
                .id("results")
                .debug_selector(|| "results".to_string())
                .track_focus(&self.list_focus)
                .control(Role::List, t!("list.name"))
                .when(dimmed, |el| el.opacity(0.5))
                // Enter on the list opens the first result; Up and Down move.
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    if matches!(event, ClickEvent::Keyboard(_)) && this.selected.is_none() {
                        this.move_selection(1, cx);
                    }
                }))
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child({
                    // Only the rows in view are built, so thousands of
                    // results cost no more to draw than a screenful.
                    let visible = visible.clone();
                    uniform_list(
                        "result-rows",
                        visible.len(),
                        cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                            range
                                .map(|position| {
                                    this.render_row(
                                        visible[position],
                                        (position, visible.len()),
                                        cx,
                                    )
                                })
                                .collect::<Vec<_>>()
                        }),
                    )
                    .flex_1()
                    .px_2()
                    .track_scroll(&self.scroll)
                    .on_scroll(cx.listener(|this, event, _, cx| this.wheel(true, event, cx)))
                })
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
                // Fallback results and the seed node's lists are
                // repositories only, so the type tabs would have nothing to
                // filter.
                if self.notice.is_some() || self.view.is_seed_list() {
                    toolbar().child(self.tab("tab-all", t!("kind.repos"), None, cx))
                } else {
                    toolbar()
                        .child(self.tab("tab-all", t!("tab.all"), None, cx))
                        .children(Kind::ALL.map(|kind| {
                            let id = match kind {
                                Kind::Repo => "tab-repos",
                                Kind::Issue => "tab-issues",
                                Kind::Patch => "tab-patches",
                            };
                            self.tab(id, kind.label(), Some(kind), cx)
                        }))
                }
                .child(div().flex_1())
                .children(self.render_sort_button(cx)),
            )
            .children(self.render_sort_menu(cx))
            .child(
                div()
                    .id("list-status")
                    .role(Role::Status)
                    .aria_label(match (&self.status, visible.len()) {
                        (Status::Ready, count) => {
                            let status = tn!("list.status", count, heading = heading);
                            match &sorted_by {
                                Some(sort) => {
                                    t!("list.status_sorted", status = status, sort = sort)
                                }
                                None => status,
                            }
                        }
                        (Status::Loading, _) => t!("list.searching"),
                        _ => heading.clone(),
                    })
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
                                    .debug_selector(|| "notice-show".to_string())
                                    .control(Role::Button, t!("notice.show"))
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .text_color(theme::kind_color(Kind::Issue))
                                    .hover(|style| style.text_color(theme::text()))
                                    .child(t!("notice.badge"))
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
        let link = |id: &'static str, label: String| {
            div()
                .id(id)
                .debug_selector(|| id.to_string())
                .control(Role::Link, label.clone())
                .rounded_sm()
                .text_color(theme::accent())
                .cursor_pointer()
                .hover(|style| style.text_color(theme::text()))
                .child(label)
        };

        if let (Status::Ready, Some(error)) = (&self.status, &self.stale) {
            let danger = theme::danger();
            let what = if self.view == View::Search {
                t!("stale.search_failed", query = self.active_query)
            } else {
                t!("stale.reload_failed")
            };
            let error = error.text();
            return Some(
                frame()
                    .id("stale-notice")
                    .debug_selector(|| "stale-notice".to_string())
                    .role(Role::Status)
                    .aria_label(format!("{what} {error}"))
                    .py_2()
                    .bg(danger.opacity(0.1))
                    .border_color(danger.opacity(0.3))
                    .child(div().pt(px(1.)).child(icon("icons/alert.svg", 14., danger)))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(what)
                            .child(div().text_color(theme::text_faint()).child(error))
                            .child(div().flex().child(
                                link("retry-stale", t!("action.try_again")).on_click(
                                    cx.listener(|this, _: &ClickEvent, _, cx| this.retry(cx)),
                                ),
                            )),
                    )
                    .into_any_element(),
            );
        }

        // A node that did not rank its answer: what is shown is its first
        // page, sorted here.
        if let (Status::Ready, View::MostSeeded, Some(list)) =
            (&self.status, self.view, &self.seed_list)
            && !list.ordered
        {
            let text = t!("list.unranked", node = list.node);
            return Some(
                frame()
                    .id("unranked-notice")
                    .debug_selector(|| "unranked-notice".to_string())
                    .role(Role::Status)
                    .aria_label(text.clone())
                    .py_2()
                    .child(div().pt(px(1.)).child(icon("icons/alert.svg", 14., color)))
                    .child(div().flex_1().child(text))
                    .into_any_element(),
            );
        }

        match &self.status {
            Status::Ready => {
                let notice = self.notice.as_ref()?.text();
                match self.notice_mode {
                    NoticeMode::Hidden => None,
                    NoticeMode::Compact => Some(
                        frame()
                            .id("notice-compact")
                            .debug_selector(|| "notice-compact".to_string())
                            .control(Role::Button, t!("notice.expand"))
                            .py(px(5.))
                            .items_center()
                            .cursor_pointer()
                            .hover(|style| style.bg(color.opacity(0.16)))
                            .child(icon("icons/alert.svg", 13., color))
                            .child(div().flex_1().truncate().child(t!(
                                "notice.compact",
                                node = self.fallback_node.clone().unwrap_or_else(api::seed_host)
                            )))
                            .child(icon("icons/down.svg", 13., theme::text_faint()))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.set_notice_mode(NoticeMode::Full, cx)
                            }))
                            .into_any_element(),
                    ),
                    NoticeMode::Full => Some(
                        frame()
                            .id("notice-full")
                            .role(Role::Status)
                            .aria_label(notice.clone())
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
                                                link("retry-search", t!("notice.retry")).on_click(
                                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                                        this.search_down_at = None;
                                                        this.retry(cx);
                                                    }),
                                                ),
                                            )
                                            .child(
                                                link("notice-minimize", t!("notice.minimize"))
                                                    .on_click(cx.listener(
                                                        |this, _: &ClickEvent, _, cx| {
                                                            this.set_notice_mode(
                                                                NoticeMode::Compact,
                                                                cx,
                                                            )
                                                        },
                                                    )),
                                            )
                                            .child(
                                                link("notice-hide", t!("notice.hide")).on_click(
                                                    cx.listener(|this, _: &ClickEvent, _, cx| {
                                                        this.set_notice_mode(NoticeMode::Hidden, cx)
                                                    }),
                                                ),
                                            ),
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
        label: String,
        kind: Option<Kind>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.filter == kind;
        let count = self.count(kind, cx);
        let name = match count {
            0 => label.to_string(),
            count => t!("count_named", name = label, count = count),
        };
        div()
            .id(id)
            .debug_selector(|| id.to_string())
            .control(Role::Tab, name)
            .aria_selected(active)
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
        &mut self,
        ix: usize,
        (position, total): (usize, usize),
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let text = self.row_text(ix);
        let result = &self.results[ix];
        let selected = self.selected == Some(ix);
        let saved = self.saved.contains(result);
        let local = self.is_local(result);
        let kind = result.kind();
        // The views from a seed node show each repository's seed count, and
        // Recently updated its last commit, worded as it is drawn.
        let seeds =
            (self.view.is_seed_list() && !text.seeds.is_empty()).then(|| text.seeds.clone());
        let committed = (self.view == View::MostSeeded && self.sort() == Sort::Updated)
            .then(|| self.commit_date(ix))
            .flatten()
            .map(api::format_timestamp);
        let mut spoken = text.spoken.clone();
        let join = t!("spoken.join");
        for part in [
            saved.then(|| t!("spoken.saved")),
            local.then(|| t!("spoken.local")),
            (!text.spoken_updated.is_empty()).then(|| text.spoken_updated.clone()),
            seeds.as_ref().map(ToString::to_string),
            committed
                .as_ref()
                .map(|when| t!("spoken.updated", when = when)),
        ]
        .into_iter()
        .flatten()
        {
            spoken.push_str(&join);
            spoken.push_str(&part);
        }

        div()
            .id(("row", ix))
            .debug_selector(|| format!("row-{ix}"))
            .role(Role::ListItem)
            .aria_label(spoken)
            .aria_description(text.preview.clone())
            // A long title is cut short in the row.
            .tooltip(tip(text.title.clone()))
            .aria_selected(selected)
            .aria_position_in_set(position + 1)
            .aria_size_of_set(total)
            // While the list has the keyboard, the selected row is what
            // screen readers announce as Up and Down move.
            .when(selected, |el| el.aria_active_descendant())
            // The list lays each row out by itself: without a set width a
            // row is as wide as its text and runs past the pane's edge.
            .w_full()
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
            .child(avatar(&text.title, 30.))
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
                                    .child(text.title.clone()),
                            )
                            .when(!text.updated.is_empty(), |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(theme::text_faint())
                                        .child(text.updated.clone()),
                                )
                            })
                            .when_some(committed, |el, when| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(theme::text_faint())
                                        .child(when),
                                )
                            })
                            .when_some(seeds, |el, seeds| {
                                el.child(
                                    div()
                                        .debug_selector(move || format!("seeds-{ix}"))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(3.))
                                        .text_xs()
                                        .text_color(theme::text_dim())
                                        .child(icon("icons/seed.svg", 11., theme::text_faint()))
                                        .child(seeds),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_xs()
                            .text_color(theme::text_dim())
                            .child(icon(theme::kind_icon(kind), 12., theme::kind_color(kind)))
                            .child(div().truncate().child(text.subtitle.clone()))
                            .when(local, |el| {
                                el.child(
                                    local_badge().debug_selector(move || format!("local-{ix}")),
                                )
                            }),
                    )
                    // Every row keeps the preview line, even empty, so all rows
                    // are one height and the list can skip those out of view.
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme::text_faint())
                            .truncate()
                            .child(if text.preview.is_empty() {
                                SharedString::new_static(" ")
                            } else {
                                text.preview.clone()
                            }),
                    ),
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
                    .id("idle-heading")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(t!("idle.heading"))
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("idle.heading")),
            )
            .child(
                div()
                    .id("idle-text")
                    .says(t!("idle.text"))
                    .text_xs()
                    .text_color(theme::text_dim())
                    .child(t!("idle.text")),
            )
            .child(
                button("browse-latest", "icons/repo.svg", t!("idle.browse"))
                    .border_1()
                    .border_color(theme::border())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.set_view(View::Latest(Kind::Repo), cx)
                    })),
            )
            .children(self.render_recent_heading(cx))
            .child(self.render_chips(cx))
    }

    /// Above the recent searches: what they are, and the link that clears
    /// them. Nothing while there are none.
    fn render_recent_heading(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.recent.searches.is_empty() {
            return None;
        }
        Some(
            div()
                .flex()
                .items_center()
                .gap_2()
                .pt_2()
                .text_xs()
                .child(
                    div()
                        .id("recent-heading")
                        .role(Role::Heading)
                        .aria_level(3)
                        .aria_label(t!("recent.heading"))
                        .text_color(theme::text_faint())
                        .child(t!("recent.heading")),
                )
                .child(
                    div()
                        .id("recent-clear")
                        .debug_selector(|| "recent-clear".to_string())
                        .control(Role::Button, t!("recent.clear_name"))
                        .px_1()
                        .rounded_sm()
                        .cursor_pointer()
                        .text_color(theme::accent())
                        .hover(|style| style.underline())
                        .child(t!("recent.clear"))
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.clear_recent(window, cx)
                        })),
                ),
        )
    }

    /// The searches the start screen offers: the recent ones, newest first,
    /// or a few fixed ones while there are none.
    fn render_chips(&self, cx: &mut Context<Self>) -> Div {
        let (id, chips): (&'static str, Vec<SharedString>) = if self.recent.searches.is_empty() {
            (
                "suggestion",
                SUGGESTIONS
                    .iter()
                    .map(|s| SharedString::new_static(s))
                    .collect(),
            )
        } else {
            (
                "recent",
                self.recent
                    .searches
                    .iter()
                    .map(|s| SharedString::from(s.clone()))
                    .collect(),
            )
        };
        div()
            .flex()
            .flex_wrap()
            .justify_center()
            .gap_2()
            .pt_2()
            .children(chips.into_iter().enumerate().map(|(ix, suggestion)| {
                div()
                    .id((id, ix))
                    .debug_selector(move || format!("{id}-{ix}"))
                    .control(
                        Role::Button,
                        t!("idle.suggestion", query = suggestion.as_ref()),
                    )
                    .px_3()
                    .py_1()
                    .rounded_full()
                    .border_1()
                    .border_color(theme::border())
                    .text_xs()
                    .text_color(theme::text_dim())
                    .cursor_pointer()
                    .hover(|style| style.bg(theme::hover()).text_color(theme::text()))
                    .child(suggestion.clone())
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.input
                            .update(cx, |input, cx| input.set_content(&suggestion, cx));
                        // The chip goes with the start screen; the
                        // keyboard goes to the search it started.
                        window.focus(&this.input.focus_handle(cx), cx);
                    }))
            }))
    }

    /// Two sentences on what Radicle and Radar are, shown on the first start.
    fn render_welcome(&self, cx: &mut Context<Self>) -> Div {
        div()
            .debug_selector(|| "welcome".to_string())
            .max_w(px(440.))
            .mx_6()
            .px_4()
            .py_3()
            .flex()
            .flex_col()
            .gap_2()
            .items_start()
            .rounded_lg()
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .child(
                div()
                    .id("welcome-heading")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(t!("welcome.title"))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(t!("welcome.title")),
            )
            .child(
                div()
                    .id("welcome-text")
                    .says(t!("welcome.text"))
                    .text_sm()
                    .text_color(theme::text_dim())
                    .child(t!("welcome.text")),
            )
            .child(
                button("welcome-dismiss", "icons/check.svg", t!("welcome.dismiss"))
                    .border_1()
                    .border_color(theme::border())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.first_run = false;
                        cx.notify();
                    })),
            )
    }

    fn render_error(&self, message: String, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("search-error")
            .role(Role::Alert)
            .aria_label(t!("error.spoken", message = message))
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
                    .child(t!("error.title")),
            )
            .child(div().text_xs().text_color(theme::text_dim()).child(message))
            .child(
                button("retry", "icons/refresh.svg", t!("action.try_again"))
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
                    .children(self.first_run.then(|| self.render_welcome(cx)))
                    .child(
                        div()
                            .id("pane-hint")
                            .says(t!("pane.hint"))
                            .text_color(theme::text_dim())
                            .child(t!("pane.hint")),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .pt_2()
                            .text_xs()
                            .text_color(theme::text_faint())
                            .children(
                                pane_shortcuts()
                                    .into_iter()
                                    .map(|(keys, label)| shortcut(keys, label)),
                            ),
                    ),
            );
        };

        let kind = result.kind();
        let saved = self.saved.contains(&result);
        let local = self.is_local(&result);
        let rid = result.rid().to_string();
        let title = result.title().to_string();
        let kind_name = match kind {
            Kind::Repo => t!("kind.repository"),
            Kind::Issue => t!("kind.issue"),
            Kind::Patch => t!("kind.patch"),
        };

        let actions = toolbar()
            .child(
                button("open", "icons/external.svg", t!("action.open"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.open_selected(cx))),
            )
            .child(
                button("copy-rid", "icons/copy.svg", t!("action.copy_rid")).on_click({
                    let rid = rid.clone();
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.copy(rid.clone(), &t!("what.rid"), cx)
                    })
                }),
            )
            .child(
                button("copy-link", "icons/link.svg", t!("action.copy_link")).on_click(
                    // The link is made on the click, through the node that
                    // answered by then.
                    cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(url) = this.selected_link() {
                            this.copy(url, &t!("what.link"), cx)
                        }
                    }),
                ),
            )
            .child(
                button(
                    "save",
                    if saved {
                        "icons/bookmark-filled.svg"
                    } else {
                        "icons/bookmark.svg"
                    },
                    if saved {
                        t!("action.saved")
                    } else {
                        t!("action.save")
                    },
                )
                // One name, with its state: "Save, pressed" once saved.
                .aria_label(t!("action.save"))
                .aria_toggled(if saved {
                    gpui::Toggled::True
                } else {
                    gpui::Toggled::False
                })
                .when(saved, |el| el.text_color(theme::accent()))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.toggle_saved(cx))),
            )
            .child(div().flex_1())
            .child(
                icon_button("previous", "icons/up.svg", t!("action.previous")).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.move_selection(-1, cx)),
                ),
            )
            .child(
                icon_button("next", "icons/down.svg", t!("action.next")).on_click(
                    cx.listener(|this, _: &ClickEvent, _, cx| this.move_selection(1, cx)),
                ),
            );

        let body = if result.description().trim().is_empty() {
            div()
                .text_color(theme::text_faint())
                .child(t!("pane.no_description"))
        } else {
            markdown::render(&self.detail_body)
        };

        // The README, for repositories.
        let readme = match &result {
            SearchResult::Repo(repo) => Some(self.render_readme(&repo.rid, cx)),
            _ => None,
        };

        let mut cards = div().flex().flex_wrap().gap_3();
        let mut extras = div().flex().flex_col().gap_3();
        match &result {
            SearchResult::Repo(repo) => {
                let state = self.details.get(&repo.rid);
                let detail = match state {
                    Some(DetailState::Ready(detail)) => Some(detail.clone()),
                    _ => None,
                };
                // A count the search answer lacks shows a dash until the
                // seed node's answer fills it in.
                let count = |from_detail: Option<u32>, from_result: Option<u32>| {
                    from_detail
                        .or(from_result)
                        .map_or_else(|| "–".to_string(), |value| value.to_string())
                };
                cards = cards
                    .child(stat_card(
                        "icons/seed.svg",
                        theme::kind_color(Kind::Repo),
                        count(detail.as_ref().map(|d| d.seeding), repo.seeding),
                        "stat-seeds",
                        t!("stat.seeds"),
                    ))
                    .child(stat_card(
                        "icons/patch.svg",
                        theme::kind_color(Kind::Patch),
                        count(detail.as_ref().map(|d| d.open_patches), repo.patches),
                        "stat-patches",
                        t!("stat.open_patches"),
                    ))
                    .child(stat_card(
                        "icons/issue.svg",
                        theme::kind_color(Kind::Issue),
                        count(detail.as_ref().map(|d| d.open_issues), repo.issues),
                        "stat-issues",
                        t!("stat.open_issues"),
                    ));
                let clone_command = format!("rad clone {rid}");
                extras = extras.child(self.copy_line(
                    "clone",
                    "icons/terminal.svg",
                    t!("line.clone"),
                    clone_command,
                    t!("what.clone_command"),
                    cx,
                ));
                extras = extras.children(self.render_clone(&rid, cx));
                let head = detail
                    .as_ref()
                    .and_then(|d| d.head.clone())
                    .or_else(|| repo.head.clone());
                if let Some(head) = head {
                    extras = extras.child(self.copy_line(
                        "head",
                        "icons/clock.svg",
                        t!("line.head"),
                        head,
                        t!("what.commit"),
                        cx,
                    ));
                }
                // Delegates with their names when the seed node knows them.
                let delegates: Vec<api::Delegate> = match &detail {
                    Some(detail) => detail.delegates.clone(),
                    None => repo
                        .delegates
                        .iter()
                        .flatten()
                        .map(|did| api::Delegate {
                            did: did.clone(),
                            alias: None,
                        })
                        .collect(),
                };
                for (ix, delegate) in delegates.into_iter().enumerate() {
                    // Named, so two delegates don't sound the same.
                    let what = match &delegate.alias {
                        Some(alias) => t!("what.delegate_of", alias = alias),
                        None => t!("what.delegate_short", id = short(&delegate.did, 12, 4)),
                    };
                    extras = extras.child(self.copy_line(
                        ("delegate", ix),
                        "icons/user.svg",
                        delegate.alias.unwrap_or_else(|| t!("line.delegate")),
                        delegate.did,
                        what,
                        cx,
                    ));
                }
            }
            SearchResult::Issue(_) | SearchResult::Patch(_) => {
                extras = extras.child(self.repo_line(&rid, cx));
                if let Some(id) = result.id() {
                    extras = extras.child(self.copy_line(
                        "item-id",
                        theme::kind_icon(kind),
                        if kind == Kind::Issue {
                            t!("what.issue_id")
                        } else {
                            t!("what.patch_id")
                        },
                        id.to_string(),
                        t!("what.id"),
                        cx,
                    ));
                }
            }
        }
        extras = extras.child(self.copy_line(
            "rid",
            "icons/repo.svg",
            t!("line.repository"),
            rid.clone(),
            t!("what.rid"),
            cx,
        ));

        pane.child(actions).child(
            div()
                .id("detail")
                .debug_selector(|| "detail".to_string())
                .track_focus(&self.detail_focus)
                .control(Role::Region, t!("pane.reading"))
                .track_scroll(&self.detail_scroll)
                .on_scroll(cx.listener(|this, event, _, cx| this.wheel(false, event, cx)))
                .flex_1()
                .overflow_y_scroll()
                .px(px(36.))
                .py(px(28.))
                .flex()
                .flex_col()
                .gap_5()
                .child(
                    div()
                        .text_size(markdown::scaled(22.))
                        .line_height(markdown::scaled(30.))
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
                                .id("detail-kind")
                                .says(
                                    [
                                        Some(kind_name.to_string()),
                                        local.then(|| t!("spoken.local")),
                                        Some(rid.clone()),
                                        (!result.updated().is_empty())
                                            .then(|| t!("spoken.updated", when = result.updated())),
                                    ]
                                    .into_iter()
                                    .flatten()
                                    .collect::<Vec<_>>()
                                    .join(&t!("spoken.join")),
                                )
                                // The RID can be cut short.
                                .tooltip(tip(rid.clone()))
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
                                        .child(kind_name)
                                        .when(local, |el| {
                                            el.child(
                                                local_badge()
                                                    .debug_selector(|| "local-detail".to_string()),
                                            )
                                        }),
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
                                    updated => t!("pane.updated", when = updated),
                                }),
                        ),
                )
                .child(body)
                .child(cards)
                .child(extras)
                .children(readme),
        )
    }

    /// The README section of the reading pane, or the reason there is none.
    fn render_readme(&self, rid: &str, cx: &mut Context<Self>) -> Div {
        let note = |text: String| {
            div().child(
                div()
                    .id("readme-note")
                    .says(text.clone())
                    .px_5()
                    .py_4()
                    .text_color(theme::text_faint())
                    .child(text),
            )
        };
        let (name, body) = match self.details.get(rid) {
            Some(DetailState::Ready(detail)) => match &detail.readme {
                // Still being parsed.
                Some(readme) if self.readme.is_empty() => {
                    (readme.name.clone(), note(t!("readme.loading")))
                }
                Some(readme) => (
                    readme.name.clone(),
                    div().px_5().py_4().child(markdown::render(&self.readme)),
                ),
                None => match &detail.readme_error {
                    Some(reason) => ("README".to_string(), self.detail_failure(rid, reason, cx)),
                    None => ("README".to_string(), note(t!("readme.none"))),
                },
            },
            Some(DetailState::Failed(reason)) => {
                ("README".to_string(), self.detail_failure(rid, reason, cx))
            }
            _ => ("README".to_string(), note(t!("readme.loading"))),
        };
        div()
            .debug_selector(|| "readme".to_string())
            .flex_shrink_0()
            .rounded_lg()
            .border_1()
            .border_color(theme::border())
            .overflow_hidden()
            .child(
                div()
                    .id("readme-heading")
                    .role(Role::Heading)
                    .aria_level(2)
                    .aria_label(name.clone())
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_4()
                    .h(px(36.))
                    .bg(theme::surface())
                    .border_b_1()
                    .border_color(theme::border())
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::text_dim())
                    .child(icon("icons/repo.svg", 13., theme::text_dim()))
                    .child(name),
            )
            .child(body)
    }

    /// Says the README could not be loaded and why, with a Retry button.
    fn detail_failure(&self, rid: &str, reason: &str, cx: &mut Context<Self>) -> Div {
        let rid = rid.to_string();
        div()
            .px_5()
            .py_4()
            .flex()
            .flex_col()
            .items_start()
            .gap_2()
            .text_color(theme::text_faint())
            // The reason names the node, or each node tried.
            .child(
                div()
                    .id("readme-failure")
                    .role(Role::Alert)
                    .aria_label(t!("readme.failed_spoken", reason = reason))
                    .child(t!("readme.failed"))
                    .child(div().text_xs().child(reason.to_string())),
            )
            .child(
                button("retry-detail", "icons/refresh.svg", t!("action.retry")).on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.load_detail(rid.clone(), cx)
                    }),
                ),
            )
    }

    /// A labelled value in a monospace box. Clicking it copies the value.
    fn copy_line(
        &self,
        id: impl Into<gpui::ElementId>,
        icon_path: &'static str,
        label: impl Into<SharedString>,
        value: String,
        what: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let label = label.into();
        let what = what.into();
        let id: gpui::ElementId = id.into();
        let selector = format!("copy-line-{id}");
        div()
            .id(id)
            .debug_selector(move || selector.clone())
            .control(Role::Button, t!("copy.name", what = lower_first(&what)))
            .aria_description(t!("copy.describe", label = label, value = value))
            // The value is cut short in the box: the tooltip has it whole.
            .tooltip(tip(t!("copy.describe", label = label, value = value)))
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
                    .truncate()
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
                cx.listener(move |this, _: &ClickEvent, _, cx| this.copy(value.clone(), &what, cx)),
            )
    }

    /// The repository an issue or patch belongs to, by name once known, with
    /// a way to open it in Radar.
    fn repo_line(&self, rid: &str, cx: &mut Context<Self>) -> Div {
        let label = t!("line.repository");
        let name = self.repo_name(rid);
        let shown = name.clone().unwrap_or_else(|| short(rid, 14, 6));
        let show = t!("action.show_repository");
        div()
            .flex()
            .items_center()
            .gap_3()
            .px_3()
            .py(px(10.))
            .rounded_lg()
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .child(icon("icons/repo.svg", 15., theme::text_dim()))
            .child(
                div()
                    .w(px(84.))
                    .flex_shrink_0()
                    .text_xs()
                    .text_color(theme::text_dim())
                    .truncate()
                    .child(label.clone()),
            )
            .child(
                div()
                    .id("repo-name")
                    .says(t!("copy.describe", label = label, value = shown))
                    .flex_1()
                    .truncate()
                    .text_xs()
                    .when(name.is_some(), |el| el.font_weight(FontWeight::MEDIUM))
                    .when(name.is_none(), |el| el.font_family(theme::mono_font()))
                    .child(shown),
            )
            .child(
                div()
                    .id("show-repository")
                    .debug_selector(|| "show-repository".to_string())
                    .control(Role::Link, show.clone())
                    .flex_shrink_0()
                    .rounded_sm()
                    .text_xs()
                    .text_color(theme::accent())
                    .cursor_pointer()
                    .hover(|style| style.text_color(theme::text()))
                    .child(show)
                    .on_click({
                        let rid = rid.to_string();
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.show_repository(rid.clone(), cx)
                        })
                    }),
            )
    }
}

impl Render for Radar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let visible = self.visible(cx);
        // A filter or new results can hide the selected item.
        if let Some(selected) = self.selected
            && !visible.contains(&selected)
        {
            self.selected = None;
        }

        self.sync_detail(window, cx);
        self.keep_pane_at_end();
        self.toast_held = self.toast.is_some() && self.toast_focus.contains_focused(window, cx);
        self.step_glides(window, cx);
        if window.focused(cx).is_none() {
            window.focus(&self.focus, cx);
        }

        div()
            .key_context("Radar")
            .track_focus(&self.focus)
            .child(self.wheel_watch())
            .on_action(cx.listener(|this, _: &SelectNext, window, cx| {
                if this.settings_open {
                    this.move_in_settings(1, window, cx)
                } else if !this.move_in_language_menu(1, window, cx)
                    && !this.move_in_sort_menu(1, window, cx)
                {
                    this.move_selection(1, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &SelectPrevious, window, cx| {
                if this.settings_open {
                    this.move_in_settings(-1, window, cx)
                } else if !this.move_in_language_menu(-1, window, cx)
                    && !this.move_in_sort_menu(-1, window, cx)
                    && !this.recall_older(window, cx)
                {
                    this.move_selection(-1, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ClearSelection, window, cx| {
                if this.settings_open {
                    this.close_settings(window, cx);
                    return;
                }
                if this.language_menu {
                    this.close_language_menu(window, cx);
                    return;
                }
                if this.sort_menu {
                    this.close_sort_menu(window, cx);
                    return;
                }
                // A problem on screen is closed first.
                if matches!(this.toast_action, ToastAction::Close) {
                    this.dismiss_toast(cx);
                    return;
                }
                this.selected = None;
                cx.notify();
            }))
            .on_action(
                cx.listener(|this, _: &PageDown, _, cx| this.scroll_pane(PaneScroll::PageDown, cx)),
            )
            .on_action(
                cx.listener(|this, _: &PageUp, _, cx| this.scroll_pane(PaneScroll::PageUp, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ScrollToTop, _, cx| this.scroll_pane(PaneScroll::Top, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ScrollToEnd, _, cx| this.scroll_pane(PaneScroll::End, cx)),
            )
            .on_action(cx.listener(|this, _: &SpaceDown, window, cx| {
                this.space_scroll(PaneScroll::PageDown, window, cx)
            }))
            .on_action(cx.listener(|this, _: &SpaceUp, window, cx| {
                this.space_scroll(PaneScroll::PageUp, window, cx)
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                if this.settings_open {
                    return;
                }
                window.focus(&this.input.focus_handle(cx), cx);
                this.input
                    .update(cx, |input, cx| input.select_everything(window, cx));
            }))
            .on_action(cx.listener(|this, _: &FocusNext, window, cx| {
                if this.settings_open {
                    this.move_in_settings(1, window, cx)
                } else {
                    window.focus_next(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &FocusPrevious, window, cx| {
                if this.settings_open {
                    this.move_in_settings(-1, window, cx)
                } else {
                    window.focus_prev(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSelected, _, cx| {
                if !this.settings_open {
                    this.open_selected(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSaved, _, cx| {
                if !this.settings_open {
                    this.toggle_saved(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &UndoRemoval, _, cx| {
                if !this.settings_open {
                    this.undo_removal(cx)
                }
            }))
            .on_action(cx.listener(|this, _: &TextBigger, window, cx| {
                if !this.settings_open {
                    this.change_text_size(Some(1), window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &TextSmaller, window, cx| {
                if !this.settings_open {
                    this.change_text_size(Some(-1), window, cx)
                }
            }))
            .on_action(cx.listener(|this, _: &TextNormal, window, cx| {
                if !this.settings_open {
                    this.change_text_size(None, window, cx)
                }
            }))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::bg())
            .text_color(theme::text())
            .text_size(px(13.))
            .when(CUSTOM_TITLEBAR && !window.is_fullscreen(), |el| {
                el.child(render_titlebar(window))
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.render_sidebar(cx))
                    .child(self.render_list(&visible, cx))
                    .child(self.render_detail(cx)),
            )
            .when(self.settings_open, |el| {
                el.child(self.render_settings(window, cx))
            })
            .when_some(self.toast.clone(), |el, message| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(24.))
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(self.render_toast(message, cx)),
                )
            })
    }
}

impl Radar {
    /// The message at the foot of the window. Screen readers announce it.
    /// Undo and Close are buttons reached with Tab.
    fn render_toast(&self, message: SharedString, cx: &mut Context<Self>) -> Stateful<Div> {
        let undo = matches!(self.toast_action, ToastAction::Undo { .. });
        let close = matches!(self.toast_action, ToastAction::Close);
        div()
            .id("toast")
            .role(Role::Alert)
            .aria_label(message.clone())
            .track_focus(&self.toast_focus)
            .flex()
            .items_center()
            .gap_2()
            .max_w(px(640.))
            .pl_4()
            .pr(px(if undo || close { 6. } else { 16. }))
            .py(px(if undo || close { 4. } else { 8. }))
            .rounded_full()
            .bg(theme::toast())
            .border_1()
            .border_color(theme::border())
            .shadow_lg()
            .text_xs()
            .child(div().min_w_0().child(message))
            .when(undo, |el| {
                el.child(
                    div()
                        .id("toast-undo")
                        .debug_selector(|| "toast-undo".to_string())
                        .control(Role::Button, t!("toast.undo"))
                        .flex_shrink_0()
                        .px_2()
                        .py_1()
                        .rounded_full()
                        .cursor_pointer()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::accent())
                        .hover(|style| style.bg(theme::hover()))
                        .child(t!("toast.undo"))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.undo_removal(cx))),
                )
            })
            .when(close, |el| {
                el.child(
                    icon_button("toast-close", "icons/x.svg", t!("toast.close"))
                        .size(px(24.))
                        .rounded_full()
                        .on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| this.dismiss_toast(cx)),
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

/// The strip at the top of the window that stands in for the system title
/// bar: it drags the window, and on Windows carries the three window buttons.
/// macOS draws its own buttons over the left end.
fn render_titlebar(window: &Window) -> Stateful<Div> {
    let caption = |id: &'static str, icon_path: &'static str, area: WindowControlArea| {
        let close = area == WindowControlArea::Close;
        div()
            .id(id)
            .debug_selector(|| id.to_string())
            .occlude()
            .w(px(46.))
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .hover(move |style| {
                if close {
                    style.bg(gpui::rgb(0xe81123))
                } else {
                    style.bg(theme::hover())
                }
            })
            .window_control_area(area)
            .child(icon(icon_path, 14., theme::text_dim()))
    };
    div()
        .id("titlebar")
        .debug_selector(|| "titlebar".to_string())
        .h(px(TITLEBAR_HEIGHT))
        .flex_shrink_0()
        .flex()
        .window_control_area(WindowControlArea::Drag)
        // macOS zooms or minimises on a double-click, as the user has it set.
        .when(cfg!(target_os = "macos"), |el| {
            el.on_click(|event, window, _| {
                if event.click_count() == 2 {
                    window.titlebar_double_click();
                }
            })
        })
        .child(
            // The part over the sidebar takes the sidebar's colour, so the
            // two read as one piece.
            div()
                .w(px(SIDEBAR_WIDTH))
                .h_full()
                .flex_shrink_0()
                .bg(theme::sidebar_top())
                .border_r_1()
                .border_color(theme::border()),
        )
        .child(div().flex_1().h_full())
        .when(cfg!(target_os = "windows"), |el| {
            el.child(caption(
                "window-minimize",
                "icons/win-minimize.svg",
                WindowControlArea::Min,
            ))
            .child(if window.is_maximized() {
                caption(
                    "window-restore",
                    "icons/win-restore.svg",
                    WindowControlArea::Max,
                )
            } else {
                caption(
                    "window-maximize",
                    "icons/win-maximize.svg",
                    WindowControlArea::Max,
                )
            })
            .child(caption(
                "window-close",
                "icons/win-close.svg",
                WindowControlArea::Close,
            ))
        })
}

/// Plain text that screen readers read out. On Windows, AccessKit takes a
/// label's words from its value, so both are set.
trait Says {
    fn says(self, text: impl Into<SharedString>) -> Self;
}

impl Says for Stateful<Div> {
    fn says(self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.role(Role::Label)
            .aria_label(text.clone())
            .aria_value(text)
    }
}

/// Makes a control reachable with Tab, ringed when the keyboard focuses it,
/// and named for assistive tools.
trait Control {
    fn control(self, role: Role, name: impl Into<SharedString>) -> Self;
}

impl Control for Stateful<Div> {
    fn control(self, role: Role, name: impl Into<SharedString>) -> Self {
        self.tab_index(0)
            .role(role)
            .aria_label(name)
            .focus_visible(|mut style| {
                style.box_shadow = Some(vec![focus_ring()]);
                style
            })
    }
}

/// The ring around the control that has the keyboard. It is drawn inside
/// the control, over its background: an outer shadow is painted as a filled
/// box behind the control, which shows through any control without a
/// background of its own and hides its label.
pub(crate) fn focus_ring() -> gpui::BoxShadow {
    gpui::BoxShadow {
        color: theme::accent(),
        offset: gpui::point(px(0.), px(0.)),
        blur_radius: px(0.),
        spread_radius: px(2.),
        inset: true,
    }
}

/// What a result's row shows and says, worked out once per result and
/// language rather than on every draw.
struct RowText {
    title: SharedString,
    /// The shortened RID, or "Issue · " and the repository's name (or its
    /// shortened RID while the name is not known).
    subtitle: SharedString,
    /// The description on one line, cut short.
    preview: SharedString,
    /// How long ago it changed; empty without a time.
    updated: SharedString,
    /// The start of what a screen reader says: "alpha, repository".
    spoken: String,
    /// "updated 3 days ago", said last; empty without a time.
    spoken_updated: String,
    /// "21 seeds", shown and said in the views from a seed node; empty
    /// without a count.
    seeds: SharedString,
}

impl RowText {
    /// `repo` is the name of the repository an issue or patch belongs to,
    /// when known; the row shows it in place of the shortened RID.
    fn new(result: &SearchResult, repo: Option<&str>) -> Self {
        let kind = result.kind();
        let title = result.title().to_string();
        let from = || repo.map_or_else(|| short(result.rid(), 10, 4), str::to_string);
        let subtitle = match kind {
            Kind::Repo => short(result.rid(), 14, 6),
            Kind::Issue => t!("row.issue", id = from()),
            Kind::Patch => t!("row.patch", id = from()),
        };
        let kind_spoken = match (kind, repo) {
            (Kind::Issue, Some(repo)) => t!("spoken.issue_in", repo = repo),
            (Kind::Patch, Some(repo)) => t!("spoken.patch_in", repo = repo),
            _ => subtitle_spoken(kind),
        };
        let updated = result.updated();
        let spoken_updated = if updated.is_empty() {
            String::new()
        } else {
            t!("spoken.updated", when = updated)
        };
        Self {
            spoken: [title.clone(), kind_spoken].join(&t!("spoken.join")),
            title: title.into(),
            subtitle: subtitle.into(),
            preview: one_line(result.description(), 160).into(),
            updated: updated.into(),
            spoken_updated,
            seeds: match result {
                SearchResult::Repo(repo) => repo
                    .seeding
                    .map(|n| tn!("row.seeds", n))
                    .unwrap_or_default()
                    .into(),
                _ => SharedString::default(),
            },
        }
    }
}

/// Which results the list shows, and how many each tab holds, for one set
/// of results, filter text and tab.
struct Listing {
    results_version: u64,
    filter: Option<Kind>,
    text: String,
    sort: Sort,
    dates_version: u64,
    /// Indices into the results, in the order shown.
    visible: Rc<Vec<usize>>,
    /// All, then repositories, issues and patches.
    counts: [usize; 4],
}

/// A kind's place in `Listing::counts`.
fn kind_slot(kind: Kind) -> usize {
    match kind {
        Kind::Repo => 1,
        Kind::Issue => 2,
        Kind::Patch => 3,
    }
}

/// "Latest repos" and so on: the sidebar's views and the list's heading.
fn latest_name(kind: Kind) -> String {
    match kind {
        Kind::Repo => t!("nav.latest_repos"),
        Kind::Issue => t!("nav.latest_issues"),
        Kind::Patch => t!("nav.latest_patches"),
    }
}

/// The kind of a result as a screen reader says it.
fn subtitle_spoken(kind: Kind) -> String {
    match kind {
        Kind::Repo => t!("spoken.repository"),
        Kind::Issue => t!("spoken.issue"),
        Kind::Patch => t!("spoken.patch"),
    }
}

/// "Clone command" becomes "clone command"; "RID" stays as it is.
fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(first), Some(second)) if second.is_lowercase() || second == ' ' => first
            .to_lowercase()
            .chain(text[first.len_utf8()..].chars())
            .collect(),
        _ => text.to_string(),
    }
}

/// A clone started from the reading pane.
#[derive(Clone, Debug, PartialEq)]
enum CloneState {
    Running,
    Done(std::path::PathBuf),
    Failed(String),
    /// Stopped at the time limit, in minutes.
    TimedOut(u64),
    /// Stopped with the Cancel button.
    Cancelled,
}

/// "On this computer": the local Radicle node has this repository.
fn local_badge() -> Div {
    div()
        .flex_shrink_0()
        .px(px(6.))
        .rounded_full()
        .text_size(px(10.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::accent())
        .bg(theme::accent().opacity(0.12))
        .child(t!("badge.local"))
}

fn button(
    id: &'static str,
    icon_path: &'static str,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    let label: SharedString = label.into();
    div()
        .id(id)
        .debug_selector(|| id.to_string())
        .control(Role::Button, label.clone())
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

/// A button that shows only an icon: its name is its tooltip.
fn icon_button(
    id: &'static str,
    icon_path: &'static str,
    name: impl Into<SharedString>,
) -> Stateful<Div> {
    let name: SharedString = name.into();
    div()
        .id(id)
        .debug_selector(|| id.to_string())
        .control(Role::Button, name.clone())
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .cursor_pointer()
        .hover(|style| style.bg(theme::hover()))
        .child(icon(icon_path, 15., theme::text_dim()))
        .tooltip(tip(name))
}

/// The small box that shows a control's name, or text cut short, in full.
/// gpui builds it only when the pointer rests on the element.
struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let text = self.0.clone();
        div()
            .debug_selector(move || format!("tooltip {text}"))
            .max_w(px(480.))
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(theme::border())
            .bg(theme::toast())
            .shadow_lg()
            .text_color(theme::text())
            .text_xs()
            .child(self.0.clone())
    }
}

/// What `.tooltip(...)` takes, for a tooltip of `text`.
fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text = text.into();
    move |_, cx| cx.new(|_| Tip(text.clone())).into()
}

/// The settings panel's controls that take the keyboard.
struct SettingsFocus {
    theme: Vec<gpui::FocusHandle>,
    language: Vec<gpui::FocusHandle>,
    updates: gpui::FocusHandle,
    log: gpui::FocusHandle,
    close: gpui::FocusHandle,
}

/// Settings an environment variable holds. They win over the panel, which
/// says so.
#[derive(Clone, Copy, Debug, Default)]
struct Overrides {
    /// `RADAR_THEME`.
    theme: Option<theme::Choice>,
    /// `RADAR_LANG`, which picks the language at each start.
    language: Option<i18n::Lang>,
    /// `RADAR_UPDATE_CHECK=off`.
    updates_off: bool,
}

impl Overrides {
    fn from_env() -> Self {
        Self {
            theme: theme::env_choice(),
            language: i18n::env_lang(),
            updates_off: updates::turned_off_by_env(),
        }
    }
}

/// Every keyboard shortcut, as the settings panel lists it: the keys, as
/// the README's Keyboard table writes them, and what they do. A test keeps
/// this list, the README and the keys bound in step.
fn shortcuts() -> Vec<(&'static str, String)> {
    vec![
        ("Ctrl K", t!("keys.focus_search")),
        ("Ctrl C / Ctrl A", t!("keys.copy")),
        ("Enter", t!("keys.search_now")),
        ("Up / Down", t!("keys.move")),
        ("Page Up / Page Down", t!("keys.page")),
        ("Home / End", t!("keys.top_end")),
        ("Space / Shift Space", t!("keys.space")),
        ("Ctrl O", t!("keys.open")),
        ("Ctrl D", t!("keys.save")),
        ("Ctrl + / Ctrl = / Ctrl - / Ctrl 0", t!("keys.text_size")),
        ("Ctrl Z", t!("keys.undo")),
        ("Esc", t!("keys.escape")),
        ("Tab / Shift Tab", t!("keys.tab")),
        ("Enter / Space", t!("keys.press")),
    ]
}

/// Keys as this system writes them: Cmd in place of Ctrl on macOS.
fn shown_keys(keys: &str) -> String {
    if cfg!(target_os = "macos") {
        keys.replace("Ctrl ", "⌘")
    } else {
        keys.to_string()
    }
}

/// A group of the settings panel, under its name.
fn settings_group(id: &'static str, title: String) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(div().id(id).says(title.clone()).child(section_title(title)))
}

fn section_title(title: String) -> Div {
    div()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_dim())
        .child(title)
}

/// One of several choices, such as a theme. A choice an environment
/// variable holds (`locked`) is shown dimmed and takes no keyboard.
fn choice_button(
    id: impl Into<gpui::ElementId>,
    selector: String,
    focus: &gpui::FocusHandle,
    name: SharedString,
    chosen: bool,
    locked: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(move || selector.clone())
        .map(|el| {
            if locked {
                el.role(Role::RadioButton)
                    .aria_label(name.clone())
                    .opacity(0.5)
            } else {
                el.track_focus(focus)
                    .control(Role::RadioButton, name.clone())
                    .cursor_pointer()
                    .when(!chosen, |el| el.hover(|style| style.bg(theme::hover())))
            }
        })
        .aria_toggled(if chosen {
            gpui::Toggled::True
        } else {
            gpui::Toggled::False
        })
        .flex()
        .items_center()
        .gap_1()
        .px_3()
        .h(px(28.))
        .rounded_md()
        .border_1()
        .text_sm()
        .border_color(if chosen {
            theme::accent()
        } else {
            theme::border()
        })
        .when(chosen, |el| el.bg(theme::selected()))
        .when(chosen, |el| {
            el.child(icon("icons/check.svg", 12., theme::accent()))
        })
        .child(name)
}

/// An on and off switch's picture.
fn switch(on: bool) -> Div {
    div()
        .w(px(28.))
        .h(px(16.))
        .flex_shrink_0()
        .flex()
        .items_center()
        .px(px(2.))
        .rounded_full()
        .when(on, |el| el.justify_end().bg(theme::accent()))
        .when(!on, |el| el.bg(theme::border()))
        .child(div().size(px(12.)).rounded_full().bg(if on {
            gpui::white()
        } else {
            theme::text_faint()
        }))
}

fn section_label(label: String) -> Div {
    div()
        .px_2()
        .pt_4()
        .pb_1()
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::text_faint())
        .child(label.to_uppercase())
}

fn key_hint(label: impl Into<SharedString>) -> Div {
    div()
        .flex_shrink_0()
        .px(px(5.))
        .rounded_sm()
        .border_1()
        .border_color(theme::border())
        .text_size(px(10.))
        .text_color(theme::text_faint())
        .child(label.into())
}

fn shortcut(keys: impl Into<SharedString>, label: String) -> Div {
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
        .text_color(theme::avatar_text())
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

fn stat_card(
    icon_path: &'static str,
    color: Hsla,
    value: String,
    id: &'static str,
    label: String,
) -> Stateful<Div> {
    div()
        .id(id)
        .says(t!(
            "stat.spoken",
            value = value,
            label = lower_first(&label)
        ))
        .flex()
        .items_center()
        .gap_3()
        .min_w(px(150.))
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

fn empty_state(icon_path: &'static str, title: String, hint: String) -> Stateful<Div> {
    div()
        .id("empty-state")
        .role(Role::Status)
        .aria_label(t!(
            "empty.spoken",
            title = title.as_str(),
            hint = hint.as_str()
        ))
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

/// Placeholder rows shown while a search is running. They pulse, unless the
/// system or `RADAR_REDUCE_MOTION` asks for less motion (`still`).
fn render_skeleton(still: bool) -> Div {
    div()
        .debug_selector(|| "skeleton".to_string())
        .flex_1()
        .overflow_hidden()
        .children((0..7).map(|ix| {
            let bar = |width: f32| div().h(px(9.)).w(px(width)).rounded_sm().bg(theme::hover());
            let row = div()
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
                );
            if still {
                row.opacity(0.7).into_any_element()
            } else {
                row.debug_selector(move || format!("skeleton-pulse-{ix}"))
                    .with_animation(
                        ("skeleton", ix as usize),
                        Animation::new(Duration::from_millis(1200))
                            .repeat()
                            .with_easing(pulsating_between(0.35, 1.0)),
                        |row, delta| row.opacity(delta),
                    )
                    .into_any_element()
            }
        }))
}

/// The text size kept at `path`, as a factor; none when the file is
/// missing or unreadable.
fn read_text_size(path: &std::path::Path) -> Option<f32> {
    let text = std::fs::read_to_string(path).ok()?;
    let scale: f32 = text.trim().parse().ok()?;
    scale.is_finite().then(|| markdown::nearest_scale(scale))
}

fn save_text_size(path: &std::path::Path, scale: f32) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, format!("{scale}"))
}

/// A README above this size is cut, so one huge file can't stall the window.
const README_LIMIT: usize = 400_000;
/// A description above this many characters is cut, with a note, for the
/// same reason. Search results carry descriptions of any length.
const DESCRIPTION_LIMIT: usize = 20_000;

/// The part of a description the reading pane shows: at most
/// `DESCRIPTION_LIMIT` characters.
fn cut_description(description: &str) -> &str {
    match description.char_indices().nth(DESCRIPTION_LIMIT) {
        Some((end, _)) => &description[..end],
        None => description,
    }
}

/// Cuts a README that just arrived to what can be shown, so the detail
/// cache doesn't keep megabytes nobody sees. One character past
/// `README_LIMIT` is kept, so `readme_blocks` still knows to say it was cut.
fn keep_readme_limit(detail: &mut api::RepoDetail) {
    let Some(readme) = &mut detail.readme else {
        return;
    };
    if readme.content.len() <= README_LIMIT {
        return;
    }
    let mut end = README_LIMIT + 1;
    while !readme.content.is_char_boundary(end) {
        end += 1;
    }
    readme.content.truncate(end);
    readme.content.shrink_to_fit();
}

/// Turns a README into blocks: Markdown when its name says so, otherwise the
/// text as written. Its relative links open the repository's files under
/// the web address `files`.
fn readme_blocks(readme: &api::Readme, files: &str) -> Vec<markdown::Block> {
    let mut content = readme.content.as_str();
    let cut = content.len() > README_LIMIT;
    if cut {
        let mut end = README_LIMIT;
        while !content.is_char_boundary(end) {
            end -= 1;
        }
        content = &content[..end];
    }
    let name = readme.name.to_lowercase();
    let is_markdown = [".md", ".markdown", ".mdown"]
        .iter()
        .any(|ending| name.ends_with(ending));
    let mut blocks = if is_markdown {
        // The folder the README is in, when its name has one.
        let mut dir: Vec<String> = readme.name.split('/').map(str::to_string).collect();
        dir.pop();
        let base = markdown::LinkBase {
            root: files.to_string(),
            dir,
        };
        markdown::parse_in(content, markdown::RawHtml::Strip, Some(&base))
    } else {
        markdown::plain(content)
    };
    if cut {
        blocks.extend(markdown::parse(
            &t!("readme.too_long"),
            markdown::RawHtml::Strip,
        ));
    }
    blocks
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
    let mut line = String::new();
    let mut chars = 0;
    // Stops once the line is full, so a long description isn't read whole.
    for word in text.split_whitespace() {
        if chars >= max_chars {
            break;
        }
        if chars > 0 {
            line.push(' ');
            chars += 1;
        }
        for ch in word.chars().take(max_chars.saturating_sub(chars)) {
            line.push(ch);
            chars += 1;
        }
    }
    line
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
    fn readme_is_markdown_by_name_and_plain_otherwise() {
        let readme = |name: &str| api::Readme {
            name: name.to_string(),
            content: "# Title\n\ntext".to_string(),
        };
        assert!(matches!(
            readme_blocks(&readme("README.md"), "https://x.example/tree/")[0],
            markdown::Block::Heading { level: 1, .. }
        ));
        assert_eq!(
            readme_blocks(&readme("README"), "https://x.example/tree/"),
            vec![markdown::Block::Code("# Title\n\ntext".to_string())]
        );
    }

    #[test]
    fn shortcut_labels_name_the_key_that_is_bound() {
        for key in ["k", "o", "d"] {
            let keystroke = gpui::Keystroke::parse(command_key(key)).unwrap();
            let label = command_label(key);
            assert_eq!(
                keystroke.modifiers.platform,
                label.starts_with('⌘'),
                "{label}"
            );
            assert_eq!(
                keystroke.modifiers.control,
                label.starts_with("Ctrl "),
                "{label}"
            );
            assert!(label.ends_with(&key.to_uppercase()));
        }
        let pane: Vec<String> = pane_shortcuts().into_iter().map(|(keys, _)| keys).collect();
        assert!(pane.contains(&command_label("o")));
        assert!(pane.contains(&command_label("d")));
    }

    #[test]
    fn one_line_collapses_whitespace_and_caps_length() {
        assert_eq!(one_line("a\n\n  b\tc", 10), "a b c");
        assert_eq!(one_line("abcdef", 3), "abc");
    }
}

/// Drives the whole window with simulated clicks and keys, against canned
/// answers in place of the network.
#[cfg(test)]
mod ui_tests {
    use super::*;
    use gpui::{Modifiers, Pixels, TestAppContext, VisualTestContext};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    static NEXT_INDEX_FILE: AtomicUsize = AtomicUsize::new(0);

    fn repo(name: &str) -> SearchResult {
        SearchResult::Repo(api::RepoResult {
            rid: format!("rad:z{name}"),
            name: Some(name.to_string()),
            description: Some(format!("About {name}")),
            delegates: Some(vec!["did:key:z6Mk1".to_string()]),
            head: None,
            seeding: Some(1),
            patches: None,
            issues: None,
            timestamp: None,
        })
    }

    /// A repository as the Most seeded list gives it: a seed count and no
    /// issue or patch counts.
    fn seeded(name: &str, seeds: u32) -> SearchResult {
        let SearchResult::Repo(mut repo) = repo(name) else {
            unreachable!()
        };
        repo.seeding = Some(seeds);
        SearchResult::Repo(repo)
    }

    /// A repository as the Featured list gives it, with all three counts.
    fn with_counts(name: &str, seeds: u32, issues: u32, patches: u32) -> SearchResult {
        let SearchResult::Repo(mut repo) = seeded(name, seeds) else {
            unreachable!()
        };
        repo.issues = Some(issues);
        repo.patches = Some(patches);
        SearchResult::Repo(repo)
    }

    /// A backend whose search works while `search_up` is true.
    fn backend(search_up: &Arc<AtomicBool>) -> Backend {
        let search_up = search_up.clone();
        Backend {
            search: Arc::new(move |_| {
                if search_up.load(Ordering::SeqCst) {
                    Ok(vec![repo("alpha"), repo("beta"), repo("gamma")])
                } else {
                    Err(api::SearchError::Down(anyhow::anyhow!(
                        "Could not reach the search service"
                    )))
                }
            }),
            fallback: Arc::new(|_, _| {
                Ok(api::FallbackAnswer {
                    results: vec![repo("seeded")],
                    more: false,
                    node: "seed.example".to_string(),
                })
            }),
            // "rad:zalpha" is named "alpha".
            detail: Arc::new(|rid: &str, _| {
                Ok(api::RepoDetail {
                    name: rid.strip_prefix("rad:z").map(str::to_string),
                    head: Some("abc123".to_string()),
                    seeding: 4,
                    open_issues: 7,
                    open_patches: 2,
                    delegates: vec![api::Delegate {
                        did: "did:key:z6Mk1".to_string(),
                        alias: Some("cloudhead".to_string()),
                    }],
                    readme: Some(api::Readme {
                        name: "README.md".to_string(),
                        content:
                            "# Hello\n\nSee [the site](https://example.org/site).\n\n- one\n- two\n"
                                .to_string(),
                    }),
                    readme_error: None,
                    ..Default::default()
                })
            }),
            most_seeded: Arc::new(|_| {
                Ok(api::SeedList {
                    results: vec![seeded("top", 21), seeded("middle", 9), seeded("tail", 2)],
                    node: "seed.example".to_string(),
                    ordered: true,
                })
            }),
            featured: Arc::new(|_| {
                Ok(api::SeedList {
                    results: vec![
                        with_counts("pinned", 3, 5, 1),
                        with_counts("busy", 8, 40, 0),
                    ],
                    node: "seed.example".to_string(),
                    ordered: true,
                })
            }),
            last_commit: Arc::new(|_, _| Ok(None)),
            index_path: std::env::temp_dir().join(format!(
                "radar-test-{}-{}.json",
                std::process::id(),
                NEXT_INDEX_FILE.fetch_add(1, Ordering::SeqCst)
            )),
            latest_release: Arc::new(|| {
                Ok(updates::Release {
                    tag: format!("v{}", updates::CURRENT),
                    url: "https://github.com/d1dac0/radar/releases/tag/current".to_string(),
                })
            }),
            updates_path: Some(std::env::temp_dir().join(format!(
                "radar-test-updates-{}-{}.json",
                std::process::id(),
                NEXT_INDEX_FILE.fetch_add(1, Ordering::SeqCst)
            ))),
            welcome_path: None,
            language_path: None,
            text_size_path: None,
            theme_path: None,
            log_dir: None,
            recent_path: None,
            keep_history: true,
            local_repos: Arc::new(std::collections::HashSet::new),
            clone: None,
        }
    }

    /// The accessibility tree, as a screen reader connected to the window sees it.
    fn a11y(cx: &mut VisualTestContext) -> serde_json::Value {
        cx.simulate_accessibility_activation();
        cx.update(|window, _| window.refresh());
        settle(cx);
        let json = cx
            .update(|window, _| window.debug_a11y_tree_json())
            .unwrap();
        serde_json::from_str(&json).unwrap()
    }

    /// The screen-reader facts of the element whose id is `element`, such as
    /// `Name("save")` or `NamedInteger("row", 0)`.
    fn spoken(tree: &serde_json::Value, element: &str) -> serde_json::Value {
        tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .find(|node| node["element_id"] == element)
            .map(|node| node["aria"].clone())
            .unwrap_or_else(|| panic!("{element} is not in the accessibility tree"))
    }

    /// The element a screen reader treats as focused: `which` is
    /// `gpui_focus` (keyboard focus) or `active_descendant_focus`.
    fn focus_of(tree: &serde_json::Value, which: &str) -> serde_json::Value {
        let key = tree[which].as_str().unwrap_or_default();
        tree["nodes"][key]["element_id"].clone()
    }

    #[gpui::test]
    fn screen_readers_find_the_search_box_and_each_result(cx: &mut TestAppContext) {
        let (_view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        let tree = a11y(cx);
        let input = spoken(&tree, r#"Name("text-input")"#);
        assert_eq!(input["role"], "TextInput");
        assert_eq!(input["label"], "Search Radicle");
        assert_eq!(input["value"], "alpha");
        assert_eq!(
            spoken(&tree, r#"Name("list-status")"#)["label"],
            r#"Results for "alpha": 3 results"#
        );
        let first = spoken(&tree, r#"NamedInteger("row", 0)"#);
        assert_eq!(first["role"], "ListItem");
        assert_eq!(first["label"], "alpha, repository");
        assert_eq!(first["description"], "About alpha");
        assert_eq!(first["selected"], true);
        assert_eq!(first["position_in_set"], 1);
        assert_eq!(first["size_of_set"], 3);
        assert_eq!(
            spoken(&tree, r#"NamedInteger("row", 1)"#)["selected"],
            false
        );
    }

    #[gpui::test]
    fn screen_readers_hear_which_view_and_tab_is_on_and_whether_it_is_saved(
        cx: &mut TestAppContext,
    ) {
        let (_view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        let tree = a11y(cx);
        assert_eq!(spoken(&tree, r#"Name("tab-all")"#)["selected"], true);
        assert_eq!(spoken(&tree, r#"Name("tab-repos")"#)["selected"], false);
        assert_eq!(spoken(&tree, r#"Name("nav-search")"#)["selected"], true);
        // The sidebar's views don't sound like the tabs.
        assert_eq!(
            spoken(&tree, r#"Name("nav-repos")"#)["label"],
            "Latest repos"
        );
        assert_eq!(spoken(&tree, r#"Name("save")"#)["toggled"], "False");
        click("save", cx);
        let tree = a11y(cx);
        let save = spoken(&tree, r#"Name("save")"#);
        assert_eq!(save["label"], "Save");
        assert_eq!(save["toggled"], "True");
        assert_eq!(spoken(&tree, r#"Name("toast")"#)["role"], "Alert");
    }

    #[gpui::test]
    fn screen_readers_can_read_the_reading_pane(cx: &mut TestAppContext) {
        let (_view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        let tree = a11y(cx);
        let title = spoken(&tree, r#"Name("detail-title")"#);
        assert_eq!(
            (title["role"].clone(), title["label"].clone()),
            ("Heading".into(), "alpha".into())
        );
        assert_eq!(title["level"], 1);
        assert_eq!(
            spoken(&tree, r#"Name("detail-kind")"#)["label"],
            "Repository, rad:zalpha"
        );
        let seeds = spoken(&tree, r#"Name("stat-seeds")"#);
        assert_eq!(
            (seeds["label"].clone(), seeds["value"].clone()),
            ("4 seeds".into(), "4 seeds".into())
        );
        let rid = spoken(&tree, r#"Name("rid")"#);
        assert_eq!(rid["label"], "Copy RID");
        assert_eq!(rid["description"], "Repository: rad:zalpha");
        assert_eq!(
            spoken(&tree, r#"NamedInteger("delegate", 0)"#)["label"],
            "Copy delegate ID of cloudhead"
        );
        assert_eq!(spoken(&tree, r#"Name("readme-heading")"#)["level"], 2);
        // The README's text, with its heading.
        let readme: Vec<_> = tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter(|node| node["element_id"] == r#"Name("md-text")"#)
            .map(|node| (node["aria"]["role"].clone(), node["aria"]["label"].clone()))
            .collect();
        assert!(readme.contains(&("Heading".into(), "Hello".into())));
        assert!(readme.contains(&("Label".into(), "See the site.".into())));
        let paragraph = tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .find(|node| node["aria"]["label"] == "See the site.")
            .unwrap();
        // Windows reads a label's words from its value.
        assert_eq!(paragraph["aria"]["value"], "See the site.");
    }

    #[gpui::test]
    fn screen_readers_follow_the_selection_in_the_list(cx: &mut TestAppContext) {
        let (_view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        // Tab from the search box until the results list has the keyboard.
        for _ in 0..30 {
            if focus_of(&a11y(cx), "gpui_focus") == r#"Name("results")"# {
                break;
            }
            cx.simulate_keystrokes("tab");
        }
        cx.simulate_keystrokes("down");
        let tree = a11y(cx);
        assert_eq!(focus_of(&tree, "gpui_focus"), r#"Name("results")"#);
        assert_eq!(
            focus_of(&tree, "active_descendant_focus"),
            r#"NamedInteger("row", 1)"#
        );
    }

    #[gpui::test]
    fn the_language_picker_switches_the_language_and_keeps_it(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("radar-lang-ui-{}", std::process::id()));
        let path = dir.join("language");
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.language_path = Some(path.clone());
        let (view, cx) = open("alpha", backend, cx);
        assert!(cx.debug_bounds("language-es").is_none());
        click("language", cx);
        assert!(cx.debug_bounds("language-es").is_some());
        let tree = a11y(cx);
        assert_eq!(
            spoken(&tree, r#"Name("language")"#)["label"],
            "Language: English"
        );
        click("language-es", cx);
        // The list closes and everything Radar says is in Spanish.
        assert!(cx.debug_bounds("language-es").is_none());
        assert_eq!(i18n::current(), i18n::Lang::Es);
        assert_eq!(i18n::read_setting(&path).as_deref(), Some("es"));
        let tree = a11y(cx);
        assert_eq!(
            spoken(&tree, r#"Name("language")"#)["label"],
            "Idioma: Español"
        );
        assert_eq!(
            spoken(&tree, r#"Name("nav-repos")"#)["label"],
            "Repos recientes"
        );
        assert_eq!(spoken(&tree, r#"Name("save")"#)["label"], "Guardar");
        assert_eq!(
            spoken(&tree, r#"Name("text-input")"#)["label"],
            "Buscar en Radicle"
        );
        assert_eq!(
            spoken(&tree, r#"Name("list-status")"#)["label"],
            r#"Resultados de "alpha": 3 resultados"#
        );
        view.read_with(cx, |this, _| assert!(!this.language_menu));
        // The chosen language is marked in the list.
        click("language", cx);
        let tree = a11y(cx);
        let spanish = tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .find(|node| {
                node["aria"]["label"] == "Español" && node["aria"]["role"] == "MenuItemRadio"
            })
            .unwrap();
        assert_eq!(spanish["aria"]["toggled"], "True");
        i18n::set(i18n::Lang::En);
        std::fs::remove_dir_all(dir).ok();
    }

    #[gpui::test]
    fn chinese_texts_reach_the_window(cx: &mut TestAppContext) {
        i18n::set(i18n::Lang::Zh);
        let (_view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        let tree = a11y(cx);
        assert_eq!(spoken(&tree, r#"Name("tab-all")"#)["label"], "全部，3");
        assert_eq!(spoken(&tree, r#"Name("copy-rid")"#)["label"], "复制 RID");
        i18n::set(i18n::Lang::En);
    }

    #[gpui::test]
    fn screen_readers_hear_a_failed_search(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.search = Arc::new(|_| {
            Err(api::SearchError::Failed(anyhow::anyhow!(
                "the query was refused"
            )))
        });
        let (_view, cx) = open("alpha", backend, cx);
        let tree = a11y(cx);
        let error = spoken(&tree, r#"Name("search-error")"#);
        assert_eq!(error["role"], "Alert");
        assert!(
            error["label"]
                .as_str()
                .unwrap()
                .starts_with("The search did not go through.")
        );
    }

    #[gpui::test]
    fn without_rad_there_is_no_clone_button(cx: &mut TestAppContext) {
        let (_view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        assert!(cx.debug_bounds("clone-rad").is_none());
    }

    #[gpui::test]
    fn clone_asks_for_a_folder_then_runs_rad_there(cx: &mut TestAppContext) {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.clone = Some(Arc::new({
            let calls = calls.clone();
            move |rid: &str, dir: &std::path::Path, _: &api::Cancel| {
                calls
                    .lock()
                    .unwrap()
                    .push((rid.to_string(), dir.to_path_buf()));
                Ok(dir.join("alpha"))
            }
        }));
        let (view, cx) = open("alpha", backend, cx);
        click("clone-rad", cx);
        assert!(cx.did_prompt_for_paths());
        let folder = std::path::PathBuf::from("projects");
        cx.simulate_path_prompt_response({
            let folder = folder.clone();
            move |options| {
                assert!(options.directories && !options.files && !options.multiple);
                Some(vec![folder])
            }
        });
        settle(cx);
        assert_eq!(
            *calls.lock().unwrap(),
            [("rad:zalpha".to_string(), folder.clone())]
        );
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.clones.get("rad:zalpha"),
                Some(&CloneState::Done(folder.join("alpha")))
            )
        });
        assert!(cx.debug_bounds("clone-status").is_some());
        assert!(cx.debug_bounds("clone-rad").is_some());
        let status = spoken(&a11y(cx), r#"Name("clone-status")"#);
        assert_eq!(status["role"], "Status");
        assert_eq!(
            status["label"],
            format!("Cloned into {}", folder.join("alpha").display())
        );
    }

    #[gpui::test]
    fn a_cancelled_folder_picker_clones_nothing(cx: &mut TestAppContext) {
        let ran = Arc::new(AtomicBool::new(false));
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.clone = Some(Arc::new({
            let ran = ran.clone();
            move |_: &str, dir: &std::path::Path, _: &api::Cancel| {
                ran.store(true, Ordering::SeqCst);
                Ok(dir.to_path_buf())
            }
        }));
        let (view, cx) = open("alpha", backend, cx);
        click("clone-rad", cx);
        cx.simulate_path_prompt_response(|_| None);
        settle(cx);
        assert!(!ran.load(Ordering::SeqCst));
        view.read_with(cx, |this, _| assert!(this.clones.is_empty()));
    }

    #[gpui::test]
    fn a_failed_clone_says_why_and_only_one_runs_at_a_time(cx: &mut TestAppContext) {
        let runs = Arc::new(AtomicUsize::new(0));
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.clone = Some(Arc::new({
            let runs = runs.clone();
            move |_: &str, _: &std::path::Path, _: &api::Cancel| {
                runs.fetch_add(1, Ordering::SeqCst);
                anyhow::bail!("rad clone failed: no seeds found")
            }
        }));
        let (view, cx) = open("alpha", backend, cx);
        view.update(cx, |this, cx| {
            this.start_clone("rad:zalpha".into(), "a".into(), cx);
            // A second start while the first runs is ignored.
            this.start_clone("rad:zalpha".into(), "b".into(), cx);
            assert_eq!(this.clones.get("rad:zalpha"), Some(&CloneState::Running));
        });
        assert!(cx.debug_bounds("clone-rad").is_none());
        settle(cx);
        assert_eq!(runs.load(Ordering::SeqCst), 1);
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.clones.get("rad:zalpha"),
                Some(&CloneState::Failed(
                    "rad clone failed: no seeds found".into()
                ))
            )
        });
        assert!(cx.debug_bounds("clone-rad").is_some());
    }

    /// A stand-in for `rad clone` that ends as cancelled when it was told
    /// to stop before it ran.
    fn cancellable_clone() -> Arc<CloneFn> {
        Arc::new(|_: &str, dir: &std::path::Path, cancel: &api::Cancel| {
            if cancel.is_cancelled() {
                return Err(anyhow::Error::new(api::Cancelled));
            }
            Ok(dir.to_path_buf())
        })
    }

    #[gpui::test]
    fn a_running_clone_can_be_cancelled(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.clone = Some(cancellable_clone());
        let (view, cx) = open("alpha", backend, cx);
        view.update(cx, |this, cx| {
            this.start_clone("rad:zalpha".into(), "a".into(), cx)
        });
        assert!(cx.debug_bounds("clone-rad").is_none());
        // Pressed and released before the clone gets to run.
        let at = cx.debug_bounds("clone-cancel").unwrap().center();
        cx.update(|window, cx| {
            for event in [
                gpui::PlatformInput::MouseDown(gpui::MouseDownEvent {
                    position: at,
                    modifiers: Modifiers::default(),
                    button: gpui::MouseButton::Left,
                    click_count: 1,
                    first_mouse: false,
                }),
                gpui::PlatformInput::MouseUp(gpui::MouseUpEvent {
                    position: at,
                    modifiers: Modifiers::default(),
                    button: gpui::MouseButton::Left,
                    click_count: 1,
                }),
            ] {
                window.dispatch_event(event, cx);
            }
        });
        settle(cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.clones.get("rad:zalpha"), Some(&CloneState::Cancelled));
            assert!(this.clone_cancels.is_empty());
        });
        assert!(cx.debug_bounds("clone-cancel").is_none());
        assert!(cx.debug_bounds("clone-rad").is_some());
        let status = spoken(&a11y(cx), r#"Name("clone-status")"#);
        assert_eq!(status["role"], "Status");
        assert_eq!(status["label"], "Clone cancelled");
    }

    #[gpui::test]
    fn a_clone_past_its_time_limit_says_so(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.clone = Some(Arc::new(|_: &str, _: &std::path::Path, _: &api::Cancel| {
            Err(anyhow::Error::new(crate::local_node::TimedOut(
                crate::local_node::CLONE_TIME_LIMIT,
            )))
        }));
        let (view, cx) = open("alpha", backend, cx);
        view.update(cx, |this, cx| {
            this.start_clone("rad:zalpha".into(), "a".into(), cx)
        });
        settle(cx);
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.clones.get("rad:zalpha"),
                Some(&CloneState::TimedOut(10))
            )
        });
        let status = spoken(&a11y(cx), r#"Name("clone-status")"#);
        assert_eq!(status["role"], "Alert");
        assert_eq!(
            status["label"],
            "Clone stopped: rad took longer than 10 minutes. Try again, or run rad clone in a terminal."
        );
    }

    #[gpui::test]
    fn quitting_stops_a_running_clone(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.clone = Some(cancellable_clone());
        let (view, cx) = open("alpha", backend, cx);
        let cancel = view.update(cx, |this, cx| {
            this.start_clone("rad:zalpha".into(), "a".into(), cx);
            this.clone_cancels["rad:zalpha"].clone()
        });
        assert!(!cancel.is_cancelled());
        // What the quit handler runs. Quitting the test app part-way
        // through a test crashes the macOS test run, so it is called here.
        view.update(cx, |this, _| this.stop_all_clones());
        assert!(cancel.is_cancelled());
    }

    #[gpui::test]
    fn repositories_on_this_computer_are_marked(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.local_repos =
            Arc::new(|| std::collections::HashSet::from(["rad:zbeta".to_string()]));
        let (view, cx) = open("alpha", backend, cx);
        assert!(cx.debug_bounds("local-1").is_some());
        assert!(cx.debug_bounds("local-0").is_none());
        assert!(cx.debug_bounds("local-2").is_none());
        // Row 0 (alpha) is selected and not local; row 1 (beta) is.
        assert!(cx.debug_bounds("local-detail").is_none());
        click("row-1", cx);
        assert!(cx.debug_bounds("local-detail").is_some());
        view.read_with(cx, |this, _| assert_eq!(this.local.len(), 1));
    }

    #[gpui::test]
    fn without_radicle_nothing_is_marked(cx: &mut TestAppContext) {
        let (_view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        for row in ["local-0", "local-1", "local-2", "local-detail"] {
            assert!(cx.debug_bounds(row).is_none(), "{row}");
        }
    }

    fn welcome_marker() -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "radar-test-welcome-{}-{}",
            std::process::id(),
            NEXT_INDEX_FILE.fetch_add(1, Ordering::SeqCst)
        ))
    }

    #[gpui::test]
    fn the_first_start_says_what_radar_is_once(cx: &mut TestAppContext) {
        let marker = welcome_marker();
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.welcome_path = Some(marker.clone());
        let (view, cx) = open("", backend.clone(), cx);
        assert!(cx.debug_bounds("welcome").is_some());
        assert!(marker.exists());
        click("welcome-dismiss", cx);
        assert!(cx.debug_bounds("welcome").is_none());
        view.read_with(cx, |this, _| assert!(!this.first_run));
        // The next start doesn't show it again.
        let (_view, cx) = cx.add_window_view(|window, cx| Radar::new("", backend, window, cx));
        settle(cx);
        assert!(cx.debug_bounds("welcome").is_none());
        std::fs::remove_file(marker).ok();
    }

    #[gpui::test]
    fn on_the_first_start_an_outage_notice_starts_small(cx: &mut TestAppContext) {
        let marker = welcome_marker();
        let mut backend = backend(&Arc::new(AtomicBool::new(false)));
        backend.welcome_path = Some(marker.clone());
        let (view, cx) = open("alpha", backend, cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.results.len(), 1);
            assert!(this.notice.is_some());
            assert!(this.notice_mode == NoticeMode::Compact);
        });
        assert!(cx.debug_bounds("notice-compact").is_some());
        // The whole notice is still a click away.
        click("notice-compact", cx);
        view.read_with(cx, |this, _| assert!(this.notice_mode == NoticeMode::Full));
        std::fs::remove_file(marker).ok();
    }

    #[gpui::test]
    fn the_empty_screen_offers_the_latest_repositories(cx: &mut TestAppContext) {
        let (view, cx) = open("", backend(&Arc::new(AtomicBool::new(false))), cx);
        click("browse-latest", cx);
        view.read_with(cx, |this, _| {
            assert!(this.view == View::Latest(Kind::Repo));
            assert_eq!(this.results.len(), 1);
        });
    }

    fn release(tag: &str) -> updates::Release {
        updates::Release {
            tag: tag.to_string(),
            url: format!("https://github.com/d1dac0/radar/releases/tag/{tag}"),
        }
    }

    #[gpui::test]
    fn the_version_is_shown_and_a_newer_release_is_announced(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.latest_release = Arc::new(|| Ok(release("v99.0.0")));
        let path = backend.updates_path.clone().unwrap();
        let (view, cx) = open("", backend, cx);
        assert!(cx.debug_bounds("version").is_some());
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.update.as_ref().map(|r| r.tag.as_str()),
                Some("v99.0.0")
            )
        });
        click("update-available", cx);
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://github.com/d1dac0/radar/releases/tag/v99.0.0")
        );
        // The answer is kept, so the next start doesn't ask again today.
        let state = updates::UpdateState::load(&path);
        assert!(!state.due(updates::now()));
        std::fs::remove_file(path).ok();
    }

    #[gpui::test]
    fn the_same_version_or_a_failed_check_shows_nothing(cx: &mut TestAppContext) {
        let backend_same = backend(&Arc::new(AtomicBool::new(true)));
        let same_path = backend_same.updates_path.clone().unwrap();
        let (view, cx2) = open("", backend_same, cx);
        view.read_with(cx2, |this, _| assert!(this.update.is_none()));
        assert!(cx2.debug_bounds("update-available").is_none());
        std::fs::remove_file(same_path).ok();

        let mut failing = backend(&Arc::new(AtomicBool::new(true)));
        failing.latest_release = Arc::new(|| anyhow::bail!("Could not reach GitHub"));
        let path = failing.updates_path.clone().unwrap();
        let (view, cx) = open("", failing, cx);
        view.read_with(cx, |this, _| {
            assert!(this.update.is_none());
            assert!(this.toast.is_none());
        });
        // Nothing is recorded, so the next start tries again.
        assert!(!path.exists());
    }

    #[gpui::test]
    fn the_check_can_be_turned_off(cx: &mut TestAppContext) {
        let calls = Arc::new(AtomicUsize::new(0));
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.latest_release = Arc::new({
            let calls = calls.clone();
            move || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(release("v99.0.0"))
            }
        });
        let path = backend.updates_path.clone().unwrap();
        let (view, cx) = open("", backend.clone(), cx);
        click("update-off", cx);
        view.read_with(cx, |this, _| assert!(this.update.is_none()));
        let state = updates::UpdateState::load(&path);
        assert!(state.disabled);
        // A later start neither asks nor shows the release it knew about.
        let state = updates::UpdateState {
            checked_at: 0,
            ..state
        };
        state.save(&path).unwrap();
        let (view, cx) = cx.add_window_view(|window, cx| Radar::new("", backend, window, cx));
        settle(cx);
        view.read_with(cx, |this, _| assert!(this.update.is_none()));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        std::fs::remove_file(path).ok();
    }

    /// Lets the debounce, the background work and the redraw finish.
    fn settle(cx: &mut VisualTestContext) {
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(400));
        cx.run_until_parked();
        // A search's answer can select a row, whose detail loads at rest.
        cx.executor()
            .advance_clock(DETAIL_REST + Duration::from_millis(50));
        cx.run_until_parked();
    }

    fn open<'a>(
        query: &str,
        backend: Backend,
        cx: &'a mut TestAppContext,
    ) -> (Entity<Radar>, &'a mut VisualTestContext) {
        cx.update(|cx| {
            crate::text_input::bind_keys(cx);
            crate::selectable_text::bind_keys(cx);
            bind_keys(cx);
        });
        let (view, cx) = cx.add_window_view(|window, cx| Radar::new(query, backend, window, cx));
        settle(cx);
        (view, cx)
    }

    fn click(name: &'static str, cx: &mut VisualTestContext) {
        let bounds = cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("{name} is not on screen"));
        cx.simulate_click(bounds.center(), Modifiers::default());
        settle(cx);
    }

    /// Presses and releases Enter. A focused control clicks on the release.
    fn press_enter(cx: &mut VisualTestContext) {
        cx.simulate_keystrokes("enter");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").unwrap(),
        });
        settle(cx);
    }

    /// Gives the keyboard to the results list.
    fn focus_list(view: &Entity<Radar>, cx: &mut VisualTestContext) {
        view.update_in(cx, |this, window, cx| window.focus(&this.list_focus, cx));
        cx.run_until_parked();
    }

    fn command(key: &str) -> String {
        format!(
            "{}-{key}",
            if cfg!(target_os = "macos") {
                "cmd"
            } else {
                "ctrl"
            }
        )
    }

    #[gpui::test]
    fn a_search_lists_results_and_the_keyboard_moves_and_saves(cx: &mut TestAppContext) {
        let backend = backend(&Arc::new(AtomicBool::new(true)));
        let index_path = backend.index_path.clone();
        let (view, cx) = open("alpha", backend, cx);
        view.read_with(cx, |this, _| {
            assert!(matches!(this.status, Status::Ready));
            assert_eq!(this.results.len(), 3);
            assert_eq!(this.selected, Some(0));
            assert!(this.notice.is_none());
        });

        cx.simulate_keystrokes("down");
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(1)));
        cx.simulate_keystrokes("up");
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(0)));

        cx.simulate_keystrokes(&command("d"));
        let saved = LocalIndex::load_from(&index_path).unwrap();
        assert!(saved.contains(&repo("alpha")));
        cx.simulate_keystrokes(&command("d"));
        let saved = LocalIndex::load_from(&index_path).unwrap();
        assert!(!saved.contains(&repo("alpha")));
        std::fs::remove_file(index_path).ok();
    }

    #[gpui::test]
    fn a_damaged_index_is_kept_and_the_user_is_told(cx: &mut TestAppContext) {
        let backend = backend(&Arc::new(AtomicBool::new(true)));
        let index_path = backend.index_path.clone();
        let backup = index_path.with_file_name(format!(
            "{}.bad",
            index_path.file_name().unwrap().to_string_lossy()
        ));
        std::fs::write(&index_path, "{\"entries\": {\"rad:z").unwrap();
        let (view, cx) = open("alpha", backend, cx);
        view.read_with(cx, |this, _| {
            assert!(this.toast.as_ref().unwrap().contains(".bad"));
        });
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            "{\"entries\": {\"rad:z"
        );

        // Save does not write a new index over the damaged file; it says
        // where the copy is and that the file must be fixed or removed.
        cx.simulate_keystrokes(&command("d"));
        assert_eq!(
            std::fs::read_to_string(&index_path).unwrap(),
            "{\"entries\": {\"rad:z"
        );
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            "{\"entries\": {\"rad:z"
        );
        view.read_with(cx, |this, _| {
            let toast = this.toast.as_ref().unwrap();
            assert!(toast.contains(&backup.display().to_string()), "{toast}");
            assert!(!this.saved.contains(&repo("alpha")));
        });

        // Once the user removes the damaged file, Save works.
        std::fs::remove_file(&index_path).unwrap();
        cx.simulate_keystrokes(&command("d"));
        assert!(
            LocalIndex::load_from(&index_path)
                .unwrap()
                .contains(&repo("alpha"))
        );
        std::fs::remove_file(index_path).ok();
        std::fs::remove_file(backup).ok();
    }

    #[gpui::test]
    fn save_keeps_a_result_another_program_saved_meanwhile(cx: &mut TestAppContext) {
        let backend = backend(&Arc::new(AtomicBool::new(true)));
        let index_path = backend.index_path.clone();
        let (view, cx) = open("alpha", backend, cx);
        view.read_with(cx, |this, _| assert!(!this.saved.contains(&repo("alpha"))));
        // rad-meta saves the very result the user is about to save.
        let mut outside = LocalIndex::default();
        outside.set(&repo("alpha"), true);
        outside.save_to(&index_path).unwrap();

        // The window still shows it as not saved, so the key means Save.
        cx.simulate_keystrokes(&command("d"));
        assert!(
            LocalIndex::load_from(&index_path)
                .unwrap()
                .contains(&repo("alpha"))
        );
        view.read_with(cx, |this, _| {
            assert!(this.saved.contains(&repo("alpha")));
            assert_eq!(this.toast.as_deref(), Some(t!("save.saved").as_str()));
        });
        std::fs::remove_file(index_path).ok();
    }

    #[gpui::test]
    fn a_save_keeps_what_another_program_saved_meanwhile(cx: &mut TestAppContext) {
        let backend = backend(&Arc::new(AtomicBool::new(true)));
        let index_path = backend.index_path.clone();
        let (view, cx) = open("alpha", backend, cx);
        // rad-meta saves a repository while Radar is open.
        let mut outside = LocalIndex::default();
        outside.set(&repo("outside"), true);
        outside.save_to(&index_path).unwrap();

        cx.simulate_keystrokes(&command("d"));
        let on_disk = LocalIndex::load_from(&index_path).unwrap();
        assert!(on_disk.contains(&repo("alpha")));
        assert!(on_disk.contains(&repo("outside")));
        view.read_with(cx, |this, _| assert!(this.saved.contains(&repo("outside"))));
        std::fs::remove_file(index_path).ok();
    }

    #[gpui::test]
    fn a_refused_search_is_an_error_not_an_outage(cx: &mut TestAppContext) {
        let fallback_calls = Arc::new(AtomicUsize::new(0));
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.search = Arc::new(|_| {
            Err(api::SearchError::Failed(anyhow::anyhow!(
                "The search API returned status 400"
            )))
        });
        backend.fallback = Arc::new({
            let calls = fallback_calls.clone();
            move |_, _| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(api::FallbackAnswer {
                    results: vec![repo("seeded")],
                    more: false,
                    node: "seed.example".to_string(),
                })
            }
        });
        let (view, cx) = open("alpha", backend, cx);
        view.read_with(cx, |this, _| {
            assert!(
                matches!(&this.status, Status::Failed(failure) if failure.text().contains("400"))
            );
            assert!(this.search_down_at.is_none());
            assert!(this.notice.is_none());
            assert_eq!(this.listable_kinds().len(), 3);
        });
        assert_eq!(fallback_calls.load(Ordering::SeqCst), 0);
        assert!(cx.debug_bounds("nav-issues").is_some());
    }

    #[gpui::test]
    fn the_fallback_notice_names_the_node_that_answered(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(false)));
        // The first node failed inside the fallback; the second answered.
        backend.fallback = Arc::new(|_, _| {
            Ok(api::FallbackAnswer {
                results: vec![repo("seeded")],
                more: false,
                node: "second.example".to_string(),
            })
        });
        let (view, cx) = open("alpha", backend, cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.results.len(), 1);
            let notice = this.notice.as_ref().expect("a fallback notice").text();
            assert!(notice.contains("second.example"), "{notice}");
            assert_eq!(this.fallback_node.as_deref(), Some("second.example"));
        });
    }

    #[gpui::test]
    fn a_superseded_search_does_not_touch_the_outage_flag(cx: &mut TestAppContext) {
        let fallback_calls = Arc::new(AtomicUsize::new(0));
        let mut backend = backend(&Arc::new(AtomicBool::new(false)));
        backend.fallback = Arc::new({
            let calls = fallback_calls.clone();
            move |_, _| {
                calls.fetch_add(1, Ordering::SeqCst);
                anyhow::bail!("Could not reach the seed node")
            }
        });
        let (view, cx) = open("", backend, cx);
        // A search starts, then the user moves to Saved before it answers.
        view.update(cx, |this, cx| {
            this.run_query("alpha".to_string(), false, cx);
            this.set_view(View::Saved, cx);
        });
        settle(cx);
        view.read_with(cx, |this, _| {
            assert!(this.search_down_at.is_none());
            assert!(this.view == View::Saved);
        });
        assert_eq!(fallback_calls.load(Ordering::SeqCst), 0);
    }

    #[gpui::test]
    fn a_failed_first_search_does_not_select_a_later_result(cx: &mut TestAppContext) {
        let search_up = Arc::new(AtomicBool::new(false));
        let mut backend = backend(&search_up);
        backend.fallback = Arc::new(|_, _| anyhow::bail!("Could not reach the seed node"));
        let (view, cx) = open("alpha", backend, cx);
        view.read_with(cx, |this, _| {
            assert!(matches!(this.status, Status::Failed(_)));
            assert!(!this.select_first_on_load);
        });
        search_up.store(true, Ordering::SeqCst);
        click("retry", cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.results.len(), 3);
            assert_eq!(this.selected, None);
        });
    }

    #[gpui::test]
    fn clicking_rows_tabs_and_copy_works(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        click("row-2", cx);
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(2)));

        click("copy-rid", cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("rad:zgamma".to_string())
        );

        click("next", cx);
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(2)));
        click("previous", cx);
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(1)));

        click("tab-issues", cx);
        view.read_with(cx, |this, cx| {
            assert!(this.filter == Some(Kind::Issue));
            assert!(this.visible(cx).is_empty());
        });
        click("tab-all", cx);
        view.read_with(cx, |this, cx| assert_eq!(this.visible(cx).len(), 3));
    }

    #[gpui::test]
    fn the_selected_repository_gets_its_counts_and_delegate_names(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        view.read_with(cx, |this, _| match this.details.get("rad:zalpha") {
            Some(DetailState::Ready(detail)) => {
                assert_eq!(detail.open_issues, 7);
                assert_eq!(detail.delegates[0].alias.as_deref(), Some("cloudhead"));
            }
            _ => panic!("the detail did not load"),
        });
        // Its README is on screen, formatted.
        view.read_with(cx, |this, cx| {
            assert_eq!(this.readme_for.as_deref(), Some("rad:zalpha"));
            let blocks = readme_document(this).read(cx).blocks();
            assert!(matches!(
                blocks[0],
                markdown::Block::Heading { level: 1, .. }
            ));
            assert!(matches!(blocks[2], markdown::Block::List { .. }));
        });
        assert!(cx.debug_bounds("readme").is_some());
        // The other rows are not fetched until they are opened.
        view.read_with(cx, |this, _| assert_eq!(this.details.len(), 1));
    }

    #[gpui::test]
    fn an_issue_without_an_id_reads_and_saves_apart_from_its_repository(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        let index_path = backend.index_path.clone();
        backend.search = Arc::new(|_| {
            Ok(vec![
                repo("alpha"),
                SearchResult::Issue(api::IssueResult {
                    rid: "rad:zalpha".to_string(),
                    id: None,
                    title: Some("An issue without an id".to_string()),
                    description: Some("Its own text".to_string()),
                    timestamp: None,
                }),
            ])
        });
        let (view, cx) = open("alpha", backend, cx);
        cx.simulate_keystrokes(&command("d"));
        cx.simulate_keystrokes("down");
        view.read_with(cx, |this, _| {
            assert_eq!(this.selected, Some(1));
            let (_, title, body) = this.detail_key.clone().unwrap();
            assert_eq!(
                (title.as_str(), body.as_str()),
                ("An issue without an id", "Its own text")
            );
            let issue = this.selected_result().unwrap();
            assert!(!this.saved.contains(issue));
        });
        std::fs::remove_file(index_path).ok();
    }

    /// A backend with `rows` repositories whose detail loads are counted,
    /// and fail while `detail_up` is false.
    fn counting(rows: usize, detail_up: &Arc<AtomicBool>) -> (Backend, Arc<AtomicUsize>) {
        let loads = Arc::new(AtomicUsize::new(0));
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        let detail = backend.detail.clone();
        backend.search =
            Arc::new(move |_| Ok((0..rows).map(|row| repo(&format!("r{row}"))).collect()));
        backend.detail = Arc::new({
            let loads = loads.clone();
            let detail_up = detail_up.clone();
            move |rid, cancel| {
                loads.fetch_add(1, Ordering::SeqCst);
                if cancel.is_cancelled() {
                    return Err(anyhow::Error::new(api::Cancelled));
                }
                if detail_up.load(Ordering::SeqCst) {
                    detail(rid, cancel)
                } else {
                    anyhow::bail!("Could not reach the seed node")
                }
            }
        });
        (backend, loads)
    }

    #[gpui::test]
    fn moving_quickly_loads_only_where_the_selection_rests(cx: &mut TestAppContext) {
        let (backend, loads) = counting(25, &Arc::new(AtomicBool::new(true)));
        let (view, cx) = open("alpha", backend, cx);
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        cx.simulate_keystrokes(&["down"; 20].join(" "));
        settle(cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.selected, Some(20));
            assert!(matches!(
                this.details.get("rad:zr20"),
                Some(DetailState::Ready(_))
            ));
        });
        assert_eq!(loads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn the_focus_ring_is_drawn_inside_the_control() {
        // An outer ring fills the whole control when it has no background.
        let ring = focus_ring();
        assert!(ring.inset);
        assert_eq!(ring.blur_radius, px(0.));
        assert_eq!(ring.spread_radius, px(2.));
    }

    #[gpui::test]
    fn a_row_with_long_text_stays_inside_the_list(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.search = Arc::new(|_| {
            let long = "a very long repository name that cannot fit in one row ".repeat(6);
            Ok(vec![repo(long.trim())])
        });
        let (_view, cx) = open("alpha", backend, cx);
        let list = cx.debug_bounds("results").unwrap();
        let row = cx.debug_bounds("row-0").unwrap();
        assert!(
            row.right() <= list.right(),
            "the row ends at {:?}, the list at {:?}",
            row.right(),
            list.right()
        );
    }

    #[gpui::test]
    fn a_long_shortcut_description_stays_inside_the_settings(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        for lang in i18n::Lang::ALL {
            switch_language(&view, lang, cx);
            click("settings-button", cx);
            let panel = cx.debug_bounds("settings").unwrap();
            for ix in 0..shortcuts().len() {
                let what = cx
                    .debug_bounds(Box::leak(
                        format!("settings-shortcut-what-{ix}").into_boxed_str(),
                    ))
                    .unwrap();
                assert!(
                    what.right() <= panel.right(),
                    "{lang:?}: shortcut {ix} ends at {:?}, the panel at {:?}",
                    what.right(),
                    panel.right()
                );
            }
            cx.simulate_keystrokes("escape");
        }
    }

    #[gpui::test]
    fn thousands_of_results_build_only_the_rows_in_view(cx: &mut TestAppContext) {
        let (backend, _loads) = counting(5_000, &Arc::new(AtomicBool::new(true)));
        let (view, cx) = open("alpha", backend, cx);
        assert!(cx.debug_bounds("row-0").is_some());
        assert!(cx.debug_bounds("row-4000").is_none());
        assert!(cx.debug_bounds("row-4999").is_none());
        // Only the rows drawn had their text worked out.
        let made = |view: &Entity<Radar>, cx: &mut VisualTestContext| {
            view.read_with(cx, |this, _| this.rows.iter().flatten().count())
        };
        let first = made(&view, cx);
        assert!(first > 0 && first < 50, "{first}");

        // The tabs still count all of them, and screen readers hear where
        // each row sits among them.
        let tree = a11y(cx);
        assert_eq!(spoken(&tree, r#"Name("tab-all")"#)["label"], "All, 5000");
        let row = spoken(&tree, r#"NamedInteger("row", 0)"#);
        assert_eq!(row["position_in_set"], 1);
        assert_eq!(row["size_of_set"], 5000);

        // Up from no selection goes to the last result and scrolls it into
        // view; the top of the list is no longer built.
        focus_list(&view, cx);
        cx.simulate_keystrokes("escape up");
        settle(cx);
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(4999)));
        assert!(cx.debug_bounds("row-4999").is_some());
        assert!(cx.debug_bounds("row-0").is_none());
        let tree = a11y(cx);
        let row = spoken(&tree, r#"NamedInteger("row", 4999)"#);
        assert_eq!(row["position_in_set"], 5000);
        assert_eq!(row["selected"], true);
        // Then Up moves one row and keeps it in view.
        cx.simulate_keystrokes("up");
        settle(cx);
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(4998)));
        assert!(cx.debug_bounds("row-4998").is_some());
        assert!(made(&view, cx) < 100);
    }

    #[gpui::test]
    fn row_text_is_made_again_in_another_language(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.search = Arc::new(|_| {
            let mut alpha = repo("alpha");
            if let SearchResult::Repo(repo) = &mut alpha {
                repo.timestamp = Some(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64,
                );
            }
            Ok(vec![alpha])
        });
        let (view, cx) = open("alpha", backend, cx);
        let label = |cx: &mut VisualTestContext| {
            spoken(&a11y(cx), r#"NamedInteger("row", 0)"#)["label"].clone()
        };
        assert_eq!(label(cx), "alpha, repository, updated today");
        view.update(cx, |this, cx| this.set_language(i18n::Lang::Es, cx));
        let spanish = label(cx);
        i18n::set(i18n::Lang::En);
        assert_eq!(spanish, "alpha, repositorio, actualizado hoy");
    }

    fn issue_in(rid: &str, id: &str, title: &str) -> SearchResult {
        SearchResult::Issue(api::IssueResult {
            rid: rid.to_string(),
            id: Some(id.to_string()),
            title: Some(title.to_string()),
            description: None,
            timestamp: None,
        })
    }

    fn patch_in(rid: &str, id: &str, title: &str) -> SearchResult {
        SearchResult::Patch(api::PatchResult {
            rid: rid.to_string(),
            id: Some(id.to_string()),
            title: Some(title.to_string()),
            description: None,
            timestamp: None,
        })
    }

    /// A backend whose search for "sync" finds an issue in `rad:zalpha` and a
    /// patch in `rad:zbeta`, and any other search finds beta and alpha. The
    /// RIDs the seed node was asked about are kept.
    fn issues_backend() -> (Backend, Arc<std::sync::Mutex<Vec<String>>>) {
        let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.search = Arc::new(|query| {
            Ok(if query == "sync" {
                vec![
                    issue_in("rad:zalpha", "abc1", "Sync stalls"),
                    patch_in("rad:zbeta", "def2", "Fix sync"),
                ]
            } else {
                vec![repo("beta"), repo("alpha")]
            })
        });
        let detail = backend.detail.clone();
        backend.detail = Arc::new({
            let asked = asked.clone();
            move |rid, cancel| {
                asked.lock().unwrap().push(rid.to_string());
                detail(rid, cancel)
            }
        });
        (backend, asked)
    }

    fn row_label(row: usize, cx: &mut VisualTestContext) -> String {
        heard(&format!(r#"NamedInteger("row", {row})"#), cx)
    }

    /// What a screen reader hears for `element`.
    fn heard(element: &str, cx: &mut VisualTestContext) -> String {
        spoken(&a11y(cx), element)["label"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    #[gpui::test]
    fn an_issue_names_its_repository_once_the_selection_rests_on_it(cx: &mut TestAppContext) {
        let (backend, asked) = issues_backend();
        let (view, cx) = open("sync", backend, cx);
        // The first answer opens the issue; its repository's name comes from
        // the seed node once the selection rests, and the row says it.
        assert_eq!(*asked.lock().unwrap(), ["rad:zalpha"]);
        assert_eq!(row_label(0, cx), "Sync stalls, issue in alpha");
        view.read_with(cx, |this, _| {
            assert_eq!(this.rows[0].as_ref().unwrap().subtitle, "Issue · alpha");
        });
        assert_eq!(heard(r#"Name("repo-name")"#, cx), "Repository: alpha");
        // The patch's repository was never asked about: no name, no request.
        assert_eq!(row_label(1, cx), "Fix sync, patch");
        view.read_with(cx, |this, _| {
            let row = this.rows[1].as_ref().unwrap();
            assert_eq!(
                row.subtitle,
                format!("Patch · {}", short("rad:zbeta", 10, 4))
            );
        });
        assert_eq!(asked.lock().unwrap().len(), 1);
    }

    #[gpui::test]
    fn an_issue_of_an_unknown_repository_keeps_its_id(cx: &mut TestAppContext) {
        let (mut backend, _) = issues_backend();
        backend.detail = Arc::new(|_, _| anyhow::bail!("The seed node does not have it"));
        let (_view, cx) = open("sync", backend, cx);
        assert_eq!(row_label(0, cx), "Sync stalls, issue");
        assert_eq!(heard(r#"Name("repo-name")"#, cx), "Repository: rad:zalpha");
        // It can still be looked for.
        assert!(cx.debug_bounds("show-repository").is_some());
    }

    #[gpui::test]
    fn a_repository_in_the_list_names_its_issues_without_a_request(cx: &mut TestAppContext) {
        let (mut backend, asked) = issues_backend();
        backend.search = Arc::new(|_| {
            Ok(vec![
                issue_in("rad:zgamma", "abc1", "Sync stalls"),
                repo("gamma"),
            ])
        });
        let (view, cx) = open("sync", backend, cx);
        assert_eq!(row_label(0, cx), "Sync stalls, issue in gamma");
        assert!(asked.lock().unwrap().is_empty());
        // Show repository selects the repository already listed.
        click("show-repository", cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.selected, Some(1));
            assert_eq!(this.active_query, "sync");
        });
    }

    #[gpui::test]
    fn show_repository_searches_for_it_and_opens_it(cx: &mut TestAppContext) {
        let (backend, _) = issues_backend();
        let (view, cx) = open("sync", backend, cx);
        click("show-repository", cx);
        view.read_with(cx, |this, cx| {
            assert_eq!(this.input_text(cx), "alpha");
            assert_eq!(this.results_query, "alpha");
            let open = this.selected_result().expect("the repository is open");
            assert_eq!((open.kind(), open.rid()), (Kind::Repo, "rad:zalpha"));
        });
        assert_eq!(heard(r#"Name("detail-title")"#, cx), "alpha");
    }

    #[gpui::test]
    fn show_repository_from_saved_goes_back_to_search(cx: &mut TestAppContext) {
        let (backend, _) = issues_backend();
        let (view, cx) = open("sync", backend, cx);
        // The patch, in rad:zbeta ("rad:zalpha" is not a valid RID, so a
        // saved issue there would not be listed).
        click("row-1", cx);
        click("save", cx);
        click("nav-saved", cx);
        click("row-0", cx);
        click("show-repository", cx);
        view.read_with(cx, |this, cx| {
            assert!(this.view == View::Search);
            assert_eq!(this.input_text(cx), "beta");
            let open = this.selected_result().expect("the repository is open");
            assert_eq!((open.kind(), open.rid()), (Kind::Repo, "rad:zbeta"));
        });
    }

    #[gpui::test]
    fn a_failed_detail_is_retried_from_the_pane_and_on_reselect(cx: &mut TestAppContext) {
        let detail_up = Arc::new(AtomicBool::new(false));
        let (backend, loads) = counting(3, &detail_up);
        let (view, cx) = open("alpha", backend, cx);
        view.read_with(cx, |this, _| {
            assert!(matches!(
                this.details.get("rad:zr0"),
                Some(DetailState::Failed(reason)) if reason.contains("seed node")
            ));
        });
        // The Retry button loads it again.
        click("retry-detail", cx);
        assert_eq!(loads.load(Ordering::SeqCst), 2);

        // Moving away and back retries too, and this time it works.
        detail_up.store(true, Ordering::SeqCst);
        click("row-1", cx);
        click("row-0", cx);
        view.read_with(cx, |this, _| {
            assert!(matches!(
                this.details.get("rad:zr0"),
                Some(DetailState::Ready(_))
            ));
            assert_eq!(this.readme_for.as_deref(), Some("rad:zr0"));
        });
        assert!(cx.debug_bounds("retry-detail").is_none());
    }

    #[gpui::test]
    fn the_arrow_keys_still_move_after_clicking_retry(cx: &mut TestAppContext) {
        let detail_up = Arc::new(AtomicBool::new(false));
        let (backend, _loads) = counting(3, &detail_up);
        let (view, cx) = open("alpha", backend, cx);
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(0)));
        // The button goes away while the README loads again, and takes the
        // focus with it.
        click("retry-detail", cx);
        cx.simulate_keystrokes("down");
        settle(cx);
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(1)));
        cx.simulate_keystrokes("up");
        settle(cx);
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(0)));
    }

    #[gpui::test]
    fn a_new_search_tells_the_previous_one_to_stop(cx: &mut TestAppContext) {
        let (view, cx) = open("", backend(&Arc::new(AtomicBool::new(false))), cx);
        let first = view.update(cx, |this, cx| {
            this.run_query("alpha".to_string(), false, cx);
            this.search_cancel.clone()
        });
        let second = view.update(cx, |this, cx| {
            this.run_query("beta".to_string(), false, cx);
            this.search_cancel.clone()
        });
        assert!(first.is_cancelled());
        assert!(!second.is_cancelled());
        settle(cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.active_query, "beta");
            assert_eq!(this.results.len(), 1);
        });
    }

    #[gpui::test]
    fn moving_on_stops_a_detail_load_and_reselecting_loads_it_again(cx: &mut TestAppContext) {
        let (backend, loads) = counting(3, &Arc::new(AtomicBool::new(true)));
        let (view, cx) = open("alpha", backend, cx);
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        // A load for row 2 is under way when the selection moves to row 1.
        let token = cx.update(|window, cx| {
            view.update(cx, |this, cx| {
                this.selected = Some(2);
                this.sync_detail(window, cx);
                this.load_detail("rad:zr2".to_string(), cx);
                let token = this.detail_cancels["rad:zr2"].clone();
                this.selected = Some(1);
                this.sync_detail(window, cx);
                token
            })
        });
        assert!(token.is_cancelled());
        settle(cx);
        view.read_with(cx, |this, _| {
            // Forgotten, not marked as failed, and nothing left running.
            assert!(!this.details.contains_key("rad:zr2"));
            assert!(this.detail_cancels.is_empty());
            assert!(matches!(
                this.details.get("rad:zr1"),
                Some(DetailState::Ready(_))
            ));
        });
        let before = loads.load(Ordering::SeqCst);
        click("row-2", cx);
        assert_eq!(loads.load(Ordering::SeqCst), before + 1);
        view.read_with(cx, |this, _| {
            assert!(matches!(
                this.details.get("rad:zr2"),
                Some(DetailState::Ready(_))
            ))
        });
    }

    #[gpui::test]
    fn a_failed_readme_is_not_shown_as_missing(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.detail = Arc::new(|_, _| {
            Ok(api::RepoDetail {
                name: None,
                head: Some("abc123".to_string()),
                seeding: 1,
                open_issues: 0,
                open_patches: 0,
                delegates: Vec::new(),
                readme: None,
                readme_error: Some("The seed node returned status 503".to_string()),
                ..Default::default()
            })
        });
        let (view, cx) = open("alpha", backend, cx);
        assert!(cx.debug_bounds("retry-detail").is_some());
        view.read_with(cx, |this, _| {
            assert!(this.details.get("rad:zalpha").unwrap().retryable());
        });
    }

    #[gpui::test]
    fn the_detail_cache_has_a_limit(cx: &mut TestAppContext) {
        let (backend, loads) = counting(3, &Arc::new(AtomicBool::new(true)));
        let (view, cx) = open("alpha", backend, cx);
        view.update(cx, |this, cx| {
            for n in 0..(DETAIL_CACHE + 20) {
                this.load_detail(format!("rad:zextra{n}"), cx);
            }
        });
        settle(cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.details.len(), DETAIL_CACHE);
            assert_eq!(this.detail_order.len(), DETAIL_CACHE);
            // The oldest went first; the newest stay.
            assert!(!this.details.contains_key("rad:zr0"));
            assert!(
                this.details
                    .contains_key(&format!("rad:zextra{}", DETAIL_CACHE + 19))
            );
        });
        assert_eq!(loads.load(Ordering::SeqCst), DETAIL_CACHE + 21);
    }

    #[gpui::test]
    fn a_theme_change_builds_the_description_and_readme_again(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.search = Arc::new(|_| {
            let mut result = repo("alpha");
            if let SearchResult::Repo(repo) = &mut result {
                repo.description = Some("Run `radar` to start".to_string());
            }
            Ok(vec![result])
        });
        let (view, cx) = open("alpha", backend, cx);
        let built = |this: &Radar| {
            let description = match this.detail_body.first() {
                Some(markdown::Node::Document(document)) => document.entity_id(),
                _ => panic!("the description is not a document"),
            };
            let readme = match this.readme.first() {
                Some(markdown::Node::Document(document)) => document.entity_id(),
                _ => panic!("the README is not built"),
            };
            (description, readme)
        };
        let before = view.read_with(cx, |this, _| built(this));
        view.update_in(cx, |this, window, cx| this.follow_appearance(window, cx));
        settle(cx);
        let after = view.read_with(cx, |this, _| built(this));
        assert_ne!(before.0, after.0, "the description was not built again");
        assert_ne!(before.1, after.1, "the README was not built again");
    }

    #[gpui::test]
    fn a_long_readme_is_shown_whole_and_scrolls(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.detail = Arc::new(|_, _| {
            Ok(api::RepoDetail {
                name: None,
                head: None,
                seeding: 1,
                open_issues: 0,
                open_patches: 0,
                delegates: Vec::new(),
                readme: Some(api::Readme {
                    name: "README.md".to_string(),
                    content: "A paragraph of the README.\n\n".repeat(120),
                }),
                readme_error: None,
                ..Default::default()
            })
        });
        let (view, cx) = open("alpha", backend, cx);
        view.read_with(cx, |this, cx| {
            assert_eq!(readme_document(this).read(cx).blocks().len(), 120)
        });
        // Taller than any window: the pane scrolls, the README is not squeezed.
        let readme = cx.debug_bounds("readme").unwrap();
        assert!(readme.size.height > px(2000.), "{:?}", readme.size.height);
    }

    fn readme_document(this: &Radar) -> &Entity<markdown::Document> {
        match this.readme.as_slice() {
            [markdown::Node::Document(document)] => document,
            _ => panic!("the README is not a document"),
        }
    }

    fn with_readme(content: String) -> Backend {
        with_readme_named("README.md", content)
    }

    fn with_readme_named(name: &str, content: String) -> Backend {
        let name = name.to_string();
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.detail = Arc::new(move |_, _| {
            Ok(api::RepoDetail {
                name: None,
                head: None,
                seeding: 1,
                open_issues: 0,
                open_patches: 0,
                delegates: Vec::new(),
                readme: Some(api::Readme {
                    name: name.clone(),
                    content: content.clone(),
                }),
                readme_error: None,
                ..Default::default()
            })
        });
        backend
    }

    #[gpui::test]
    fn a_huge_readme_draws_only_the_blocks_in_view(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", with_readme(markdown::bench::big_readme()), cx);
        let drawn = view.read_with(cx, |this, cx| {
            let document = readme_document(this).read(cx);
            assert!(document.blocks().len() > 10_000);
            document.drawn()
        });
        assert_eq!(drawn.start, 0);
        assert!(drawn.len() < 150, "{drawn:?}");

        // Scrolled far down, other blocks are drawn, and still only a few.
        let readme = cx.debug_bounds("readme").unwrap();
        for _ in 0..5 {
            cx.simulate_event(gpui::ScrollEvent {
                position: gpui::point(readme.center().x, px(400.)),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-4000.))),
                ..Default::default()
            });
            settle(cx);
        }
        let drawn = view.read_with(cx, |this, cx| readme_document(this).read(cx).drawn());
        assert!(drawn.start > 100, "{drawn:?}");
        assert!(drawn.len() < 150, "{drawn:?}");
    }

    #[gpui::test]
    fn a_plain_text_readme_draws_only_the_parts_in_view(cx: &mut TestAppContext) {
        let (view, cx) = open(
            "alpha",
            with_readme_named("README", markdown::bench::big_plain_readme()),
            cx,
        );
        let (drawn, parts) = view.read_with(cx, |this, cx| {
            let document = readme_document(this).read(cx);
            // One block of text, in parts that draw as one.
            assert!(document.blocks().len() > 40, "{}", document.blocks().len());
            assert!(
                document
                    .blocks()
                    .iter()
                    .all(|block| matches!(block, markdown::Block::Code(_)))
            );
            let seams = document.seams();
            assert!(!seams[0].joins_previous && seams[0].joins_next);
            assert!(!seams[seams.len() - 1].joins_next);
            (document.drawn(), document.blocks().len())
        });
        assert_eq!(drawn.start, 0);
        assert!(drawn.len() < 10, "{drawn:?} of {parts}");

        let readme = cx.debug_bounds("readme").unwrap();
        for _ in 0..5 {
            cx.simulate_event(gpui::ScrollEvent {
                position: gpui::point(readme.center().x, px(400.)),
                delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-4000.))),
                ..Default::default()
            });
            settle(cx);
        }
        let drawn = view.read_with(cx, |this, cx| readme_document(this).read(cx).drawn());
        assert!(drawn.start > 0, "{drawn:?}");
        assert!(drawn.len() < 10, "{drawn:?}");
    }

    #[gpui::test]
    fn the_readme_kept_in_memory_is_cut_to_what_is_shown(cx: &mut TestAppContext) {
        let content = "é".repeat(600_000);
        let (view, cx) = open("alpha", with_readme_named("README", content), cx);
        view.read_with(cx, |this, cx| {
            let rid = this.selected_result().unwrap().rid().to_string();
            let Some(DetailState::Ready(detail)) = this.details.get(&rid) else {
                panic!("the detail did not load");
            };
            let kept = &detail.readme.as_ref().unwrap().content;
            assert!(kept.len() > README_LIMIT && kept.len() <= README_LIMIT + 4);
            // And the pane still says the README goes on.
            let document = readme_document(this).read(cx);
            let Some(markdown::Block::Paragraph(note)) = document.blocks().last() else {
                panic!("no note at the end");
            };
            assert!(t!("readme.too_long").contains(&note.text), "{}", note.text);
        });
    }

    #[gpui::test]
    fn a_long_description_is_cut_and_drawn_by_view(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        // 60,000 characters in paragraphs, as a long issue body might be.
        let paragraph = format!("{}\n\n", "ü word ".repeat(3));
        let description = paragraph.repeat(60_000 / paragraph.chars().count() + 1);
        backend.search = Arc::new(move |_| {
            let mut result = repo("alpha");
            if let SearchResult::Repo(repo) = &mut result {
                repo.description = Some(description.clone());
            }
            Ok(vec![result])
        });
        let (view, cx) = open("alpha", backend, cx);
        view.read_with(cx, |this, cx| {
            let (_, _, kept) = this.detail_key.as_ref().unwrap();
            assert_eq!(kept.chars().count(), DESCRIPTION_LIMIT);
            let Some(markdown::Node::Document(document)) = this.detail_body.first() else {
                panic!("the description is not a document");
            };
            let document = document.read(cx);
            let Some(markdown::Block::Paragraph(note)) = document.blocks().last() else {
                panic!("no note at the end");
            };
            assert!(
                t!("detail.description_too_long").contains(&note.text),
                "{}",
                note.text
            );
            // Only the paragraphs near the view are drawn.
            assert!(document.drawn().len() < document.blocks().len() / 4);
        });

        // A redraw with the same selection builds nothing again.
        let before = view.read_with(cx, |this, _| match this.detail_body.first() {
            Some(markdown::Node::Document(document)) => document.entity_id(),
            _ => unreachable!(),
        });
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let after = view.read_with(cx, |this, _| match this.detail_body.first() {
            Some(markdown::Node::Document(document)) => document.entity_id(),
            _ => unreachable!(),
        });
        assert_eq!(before, after);
    }

    #[gpui::test]
    fn saving_marks_at_once_and_writes_off_the_interface_thread(cx: &mut TestAppContext) {
        let backend = backend(&Arc::new(AtomicBool::new(true)));
        let index_path = backend.index_path.clone();
        let (view, cx) = open("alpha", backend, cx);
        view.update(cx, |this, cx| {
            this.toggle_saved(cx);
            // The mark is on before the file is written.
            assert!(this.saved.contains(&repo("alpha")));
            assert!(!index_path.exists());
        });
        cx.run_until_parked();
        assert!(
            LocalIndex::load_from(&index_path)
                .unwrap()
                .contains(&repo("alpha"))
        );

        // Two quick changes are written in order: the last one wins.
        view.update(cx, |this, cx| {
            this.toggle_saved(cx);
            this.toggle_saved(cx);
            assert!(this.saved.contains(&repo("alpha")));
        });
        cx.run_until_parked();
        assert!(
            LocalIndex::load_from(&index_path)
                .unwrap()
                .contains(&repo("alpha"))
        );
        view.read_with(cx, |this, _| assert!(this.saved.contains(&repo("alpha"))));
        std::fs::remove_file(index_path).ok();
    }

    #[gpui::test]
    fn turning_the_update_check_off_writes_off_the_interface_thread(cx: &mut TestAppContext) {
        let backend = backend(&Arc::new(AtomicBool::new(true)));
        let path = backend.updates_path.clone().unwrap();
        let (view, cx) = open("", backend, cx);
        let written = || std::fs::read_to_string(&path).unwrap_or_default();
        let before = written();
        view.update(cx, |this, cx| {
            this.turn_off_update_check(cx);
            assert_eq!(written(), before);
        });
        cx.run_until_parked();
        assert!(updates::UpdateState::load(&path).disabled);
        std::fs::remove_file(path).ok();
    }

    #[gpui::test]
    fn links_in_the_readme_still_open(cx: &mut TestAppContext) {
        let (_, cx) = open(
            "alpha",
            with_readme("[the site](https://example.org/site) and more words".to_string()),
            cx,
        );
        // The README's paragraph is the last text drawn.
        let text = cx.debug_bounds("md-text").unwrap();
        cx.simulate_click(
            gpui::point(text.left() + px(10.), text.top() + px(5.)),
            Modifiers::default(),
        );
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.org/site"));
    }

    #[gpui::test]
    fn a_failed_search_keeps_the_earlier_results(cx: &mut TestAppContext) {
        let online = Arc::new(AtomicBool::new(true));
        let mut backend = backend(&online);
        // Nothing answers while offline, not even the fallback.
        backend.fallback = Arc::new(|_, _| anyhow::bail!("Could not reach the seed node"));
        let (view, cx) = open("alpha", backend, cx);
        online.store(false, Ordering::SeqCst);

        cx.simulate_keystrokes(&command("k"));
        cx.simulate_input("beta");
        settle(cx);
        view.read_with(cx, |this, _| {
            assert!(matches!(this.status, Status::Ready));
            assert_eq!(this.results.len(), 3);
            assert!(this.stale.is_some());
            assert_eq!(this.results_query, "alpha");
        });
        assert!(cx.debug_bounds("stale-notice").is_some());

        // Try again, back online: the new search replaces the old results.
        online.store(true, Ordering::SeqCst);
        click("retry-stale", cx);
        view.read_with(cx, |this, _| {
            assert!(this.stale.is_none());
            assert_eq!(this.results_query, "beta");
        });
        assert!(cx.debug_bounds("stale-notice").is_none());
    }

    /// What a screen reader hears for `element`.
    fn label_of(element: &str, cx: &mut VisualTestContext) -> String {
        spoken(&a11y(cx), element)["label"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    fn switch_language(view: &Entity<Radar>, lang: i18n::Lang, cx: &mut VisualTestContext) {
        view.update(cx, |this, cx| this.set_language(lang, cx));
        settle(cx);
    }

    #[gpui::test]
    fn a_language_switch_rewords_the_fallback_notice_on_screen(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(false))), cx);
        let notice = r#"Name("notice-full")"#;
        let english = t!("fallback.notice", node = "seed.example");
        assert_eq!(label_of(notice, cx), english);
        switch_language(&view, i18n::Lang::Es, cx);
        let spanish = t!("fallback.notice", node = "seed.example");
        assert_ne!(spanish, english);
        assert_eq!(label_of(notice, cx), spanish);
        i18n::set(i18n::Lang::En);
    }

    #[gpui::test]
    fn a_language_switch_rewords_a_failed_search(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(false)));
        backend.fallback = Arc::new(|_, _| anyhow::bail!("Could not reach the seed node"));
        let (view, cx) = open("alpha", backend, cx);
        let error = r#"Name("search-error")"#;
        let said = || {
            t!(
                "error.spoken",
                message = t!(
                    "fallback.no_answer",
                    error = "Could not reach the search service",
                    detail = "Could not reach the seed node"
                )
            )
        };
        assert_eq!(label_of(error, cx), said());
        switch_language(&view, i18n::Lang::Fr, cx);
        assert!(label_of(error, cx).starts_with("La recherche n"));
        assert_eq!(label_of(error, cx), said());
        i18n::set(i18n::Lang::En);
    }

    #[gpui::test]
    fn a_language_switch_rewords_the_earlier_results_line(cx: &mut TestAppContext) {
        let online = Arc::new(AtomicBool::new(true));
        let mut backend = backend(&online);
        backend.fallback = Arc::new(|_, _| anyhow::bail!("Could not reach the seed node"));
        let (view, cx) = open("alpha", backend, cx);
        online.store(false, Ordering::SeqCst);
        cx.simulate_keystrokes(&command("k"));
        cx.simulate_input("beta");
        settle(cx);
        let stale = r#"Name("stale-notice")"#;
        let said = || {
            format!(
                "{} {}",
                t!("stale.search_failed", query = "beta"),
                t!(
                    "fallback.no_answer",
                    error = "Could not reach the search service",
                    detail = "Could not reach the seed node"
                )
            )
        };
        assert_eq!(label_of(stale, cx), said());
        switch_language(&view, i18n::Lang::Pt, cx);
        assert!(label_of(stale, cx).starts_with("A pesquisa"));
        assert_eq!(label_of(stale, cx), said());
        i18n::set(i18n::Lang::En);
    }

    #[gpui::test]
    fn a_language_switch_rewords_the_note_under_a_very_long_readme(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        let detail = backend.detail.clone();
        backend.detail = Arc::new(move |rid, cancel| {
            let mut detail = detail(rid, cancel)?;
            detail.readme = Some(api::Readme {
                name: "README".to_string(),
                content: "word ".repeat(README_LIMIT / 5 + 10),
            });
            Ok(detail)
        });
        let (view, cx) = open("alpha", backend, cx);
        let last_block = |view: &Entity<Radar>, cx: &mut VisualTestContext| {
            view.read_with(cx, |this, cx| match this.readme.first() {
                Some(markdown::Node::Document(document)) => {
                    document.read(cx).blocks().last().cloned()
                }
                _ => None,
            })
        };
        let note = || markdown::parse(&t!("readme.too_long"), markdown::RawHtml::Strip).pop();
        assert_eq!(last_block(&view, cx), note());
        switch_language(&view, i18n::Lang::Zh, cx);
        assert!(note().is_some());
        assert_eq!(last_block(&view, cx), note());
        i18n::set(i18n::Lang::En);
    }

    #[gpui::test]
    fn a_language_switch_rewords_the_note_under_a_very_long_description(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.search = Arc::new(move |_| {
            let mut result = repo("alpha");
            if let SearchResult::Repo(repo) = &mut result {
                repo.description = Some("word ".repeat(DESCRIPTION_LIMIT));
            }
            Ok(vec![result])
        });
        let (view, cx) = open("alpha", backend, cx);
        let last_block = |view: &Entity<Radar>, cx: &mut VisualTestContext| {
            view.read_with(cx, |this, cx| match this.detail_body.first() {
                Some(markdown::Node::Document(document)) => {
                    document.read(cx).blocks().last().cloned()
                }
                _ => None,
            })
        };
        let note =
            || markdown::parse(&t!("detail.description_too_long"), markdown::RawHtml::Strip).pop();
        assert_eq!(last_block(&view, cx), note());
        switch_language(&view, i18n::Lang::Fr, cx);
        assert!(note().is_some());
        assert_eq!(last_block(&view, cx), note());
        i18n::set(i18n::Lang::En);
    }

    #[gpui::test]
    fn missing_titles_and_pictures_follow_the_language(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.search = Arc::new(|_| {
            // The open one has a title, so only its picture can change.
            let issue = |id: &str, title: Option<&str>| {
                SearchResult::Issue(api::IssueResult {
                    rid: "rad:zalpha".to_string(),
                    id: Some(id.to_string()),
                    title: title.map(str::to_string),
                    description: Some("![](https://example.org/a.png)".to_string()),
                    timestamp: None,
                })
            };
            Ok(vec![issue("abc1", Some("Broken")), issue("abc2", None)])
        });
        let (view, cx) = open("alpha", backend, cx);
        let texts = |cx: &mut VisualTestContext| -> Vec<String> {
            let tree = a11y(cx);
            tree["nodes"]
                .as_object()
                .unwrap()
                .values()
                .filter_map(|node| node["aria"]["label"].as_str().map(str::to_string))
                .collect()
        };
        let before = texts(cx);
        assert!(
            before.iter().any(|label| label.starts_with("(untitled), ")),
            "{before:?}"
        );
        assert!(before.contains(&"image".to_string()), "{before:?}");
        switch_language(&view, i18n::Lang::Es, cx);
        let after = texts(cx);
        assert!(
            after
                .iter()
                .any(|label| label.starts_with("(sin título), ")),
            "{after:?}"
        );
        assert!(after.contains(&"imagen".to_string()), "{after:?}");
        assert!(!after.contains(&"image".to_string()), "{after:?}");
        i18n::set(i18n::Lang::En);
    }

    #[gpui::test]
    fn the_sidebar_names_the_search_service_in_use(cx: &mut TestAppContext) {
        let (_view, cx) = open("", backend(&Arc::new(AtomicBool::new(true))), cx);
        assert_eq!(label_of(r#"Name("service")"#, cx), api::search_host());
    }

    #[gpui::test]
    fn the_first_failed_search_shows_the_full_error(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(false)));
        backend.fallback = Arc::new(|_, _| anyhow::bail!("Could not reach the seed node"));
        let (view, cx) = open("alpha", backend, cx);
        view.read_with(cx, |this, _| {
            assert!(matches!(this.status, Status::Failed(_)));
            assert!(this.stale.is_none());
        });
        assert!(cx.debug_bounds("retry").is_some());
    }

    #[gpui::test]
    fn tab_reaches_the_sidebar_the_tabs_and_the_list(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);

        // From the search box: its clear button, seven sidebar entries, the
        // language and settings buttons, then All and Repos.
        cx.simulate_keystrokes("tab tab tab tab tab tab tab tab tab tab tab tab");
        press_enter(cx);
        view.read_with(cx, |this, _| assert!(this.filter == Some(Kind::Repo)));
        // Past Issues, Patches and the sort button to the list, where Esc
        // closes the pane.
        cx.simulate_keystrokes("tab tab tab tab");
        assert_eq!(focus_of(&a11y(cx), "gpui_focus"), r#"Name("results")"#);
        cx.simulate_keystrokes("escape");
        view.read_with(cx, |this, _| assert_eq!(this.selected, None));
        press_enter(cx);
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(0)));
        cx.simulate_keystrokes("down");
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(1)));

        // Back past the sort button, the tabs and the settings and language
        // buttons to the sidebar, to Saved.
        cx.simulate_keystrokes(
            "shift-tab shift-tab shift-tab shift-tab shift-tab shift-tab shift-tab shift-tab",
        );
        press_enter(cx);
        view.read_with(cx, |this, _| assert!(this.view == View::Saved));
    }

    #[gpui::test]
    fn ctrl_k_selects_the_search_so_typing_replaces_it(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        click("row-1", cx);
        cx.simulate_keystrokes(&command("k"));
        cx.simulate_input("beta");
        settle(cx);
        view.read_with(cx, |this, cx| {
            assert_eq!(this.input_text(cx), "beta");
            assert_eq!(this.active_query, "beta");
        });
    }

    #[gpui::test]
    fn an_outage_hides_what_cannot_work_and_the_notice_shrinks(cx: &mut TestAppContext) {
        let search_up = Arc::new(AtomicBool::new(false));
        let (view, cx) = open("alpha", backend(&search_up), cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.results.len(), 1);
            assert!(this.notice.is_some());
            assert!(this.notice_mode == NoticeMode::Full);
            assert!(this.listable_kinds() == vec![Kind::Repo]);
        });
        assert!(cx.debug_bounds("tab-issues").is_none());
        assert!(cx.debug_bounds("tab-patches").is_none());
        assert!(cx.debug_bounds("nav-issues").is_none());
        assert!(cx.debug_bounds("nav-patches").is_none());
        assert!(cx.debug_bounds("nav-repos").is_some());

        // The full notice shrinks by itself, and a click brings it back.
        cx.executor()
            .advance_clock(NOTICE_FULL_TIME + Duration::from_secs(1));
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            assert!(this.notice_mode == NoticeMode::Compact)
        });
        click("notice-compact", cx);
        view.read_with(cx, |this, _| assert!(this.notice_mode == NoticeMode::Full));
        click("notice-hide", cx);
        view.read_with(cx, |this, _| {
            assert!(this.notice_mode == NoticeMode::Hidden)
        });
        click("notice-show", cx);
        view.read_with(cx, |this, _| {
            assert!(this.notice_mode == NoticeMode::Compact)
        });

        // When search answers again, everything comes back.
        search_up.store(true, Ordering::SeqCst);
        click("notice-compact", cx);
        click("retry-search", cx);
        view.read_with(cx, |this, _| {
            assert!(this.notice.is_none());
            assert_eq!(this.results.len(), 3);
            assert_eq!(this.listable_kinds().len(), 3);
        });
        assert!(cx.debug_bounds("tab-issues").is_some());
        assert!(cx.debug_bounds("nav-issues").is_some());
    }

    #[gpui::test]
    fn latest_issues_moves_to_repositories_when_search_goes_down(cx: &mut TestAppContext) {
        let search_up = Arc::new(AtomicBool::new(true));
        let (view, cx) = open("", backend(&search_up), cx);
        search_up.store(false, Ordering::SeqCst);
        // The first failure is what tells Radar that search is down.
        click("nav-repos", cx);
        view.read_with(cx, |this, _| assert!(this.search_down_at.is_some()));
        view.update(cx, |this, cx| this.set_view(View::Latest(Kind::Issue), cx));
        settle(cx);
        view.read_with(cx, |this, _| {
            assert!(this.view == View::Latest(Kind::Repo));
            assert!(matches!(this.status, Status::Ready));
            assert_eq!(this.results.len(), 1);
            assert!(this.toast.is_some());
        });
    }

    /// A backend whose searches are counted.
    fn counted(rows: usize) -> (Backend, Arc<AtomicUsize>) {
        let searches = Arc::new(AtomicUsize::new(0));
        let (mut backend, _) = counting(rows, &Arc::new(AtomicBool::new(true)));
        let search = backend.search.clone();
        backend.search = Arc::new({
            let searches = searches.clone();
            move |query| {
                searches.fetch_add(1, Ordering::SeqCst);
                search(query)
            }
        });
        (backend, searches)
    }

    fn pane_offset(view: &Entity<Radar>, cx: &mut VisualTestContext) -> Pixels {
        view.read_with(cx, |this, _| this.detail_scroll.offset().y)
    }

    fn pane_end(view: &Entity<Radar>, cx: &mut VisualTestContext) -> Pixels {
        view.read_with(cx, |this, _| -this.detail_scroll.max_offset().y)
    }

    fn focus_pane(view: &Entity<Radar>, cx: &mut VisualTestContext) {
        view.update_in(cx, |this, window, cx| window.focus(&this.detail_focus, cx));
        cx.run_until_parked();
    }

    /// Presses and releases Space. A focused control clicks on the release.
    fn press_space(cx: &mut VisualTestContext) {
        cx.simulate_keystrokes("space");
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("space").unwrap(),
        });
        settle(cx);
    }

    #[gpui::test]
    fn page_keys_home_end_and_space_scroll_the_reading_pane(cx: &mut TestAppContext) {
        let readme = "A paragraph of the README.\n\n".repeat(120);
        let (view, cx) = open("alpha", with_readme(readme), cx);
        let page = cx.debug_bounds("detail").unwrap().size.height - px(PAGE_OVERLAP);
        assert_eq!(pane_offset(&view, cx), px(0.));

        // Page Down and Page Up work from the search box too.
        cx.simulate_keystrokes("pagedown");
        settle(cx);
        assert_eq!(pane_offset(&view, cx), -page);
        cx.simulate_keystrokes("pageup");
        settle(cx);
        assert_eq!(pane_offset(&view, cx), px(0.));

        // In the search box, End moves the caret and Space types.
        cx.simulate_keystrokes("home end space");
        settle(cx);
        assert_eq!(pane_offset(&view, cx), px(0.));
        view.read_with(cx, |this, cx| {
            assert_eq!(this.input.read(cx).content(), "alpha ")
        });

        // On the pane itself, End, Home and Space scroll it.
        focus_pane(&view, cx);
        cx.simulate_keystrokes("end");
        settle(cx);
        let end = pane_end(&view, cx);
        assert!(end < -page, "{end:?}");
        assert_eq!(pane_offset(&view, cx), end);
        cx.simulate_keystrokes("home");
        settle(cx);
        assert_eq!(pane_offset(&view, cx), px(0.));
        press_space(cx);
        assert_eq!(pane_offset(&view, cx), -page);
        cx.simulate_keystrokes("shift-space");
        settle(cx);
        assert_eq!(pane_offset(&view, cx), px(0.));

        // From the results list, Space scrolls the pane as well.
        focus_list(&view, cx);
        press_space(cx);
        assert_eq!(pane_offset(&view, cx), -page);
    }

    #[gpui::test]
    fn space_on_a_button_presses_it_and_does_not_scroll(cx: &mut TestAppContext) {
        let readme = "A paragraph of the README.\n\n".repeat(120);
        let (view, cx) = open("alpha", with_readme(readme), cx);
        // A click gives the button the keyboard.
        click("copy-rid", cx);
        cx.write_to_clipboard(ClipboardItem::new_string("something else".to_string()));
        press_space(cx);
        assert_eq!(pane_offset(&view, cx), px(0.));
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("rad:zalpha".to_string())
        );
    }

    #[gpui::test]
    fn end_reaches_the_end_of_a_huge_readme(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", with_readme(markdown::bench::big_readme()), cx);
        focus_pane(&view, cx);
        cx.simulate_keystrokes("end");
        // The README lays out what comes into view over the next frames.
        for _ in 0..3 {
            cx.update(|window, _| window.refresh());
            settle(cx);
        }
        // The blocks near the end are drawn and the pane is at its end, even
        // though their heights were only guessed before.
        let (drawn, blocks) = view.read_with(cx, |this, cx| {
            let document = readme_document(this).read(cx);
            (document.drawn(), document.blocks().len())
        });
        assert_eq!(drawn.end, blocks);
        assert!(drawn.len() < 150, "{drawn:?}");
        assert_eq!(pane_offset(&view, cx), pane_end(&view, cx));
        // Another result opens at its top.
        click("next", cx);
        assert_eq!(pane_offset(&view, cx), px(0.));
    }

    #[gpui::test]
    fn the_start_screen_suggestions_are_buttons_reached_with_tab(cx: &mut TestAppContext) {
        let (view, cx) = open("", backend(&Arc::new(AtomicBool::new(true))), cx);
        let chip = spoken(&a11y(cx), r#"NamedInteger("suggestion", 1)"#);
        assert_eq!(chip["role"], "Button");
        assert_eq!(chip["label"], "Search for radicle");

        // From the empty search box: seven sidebar entries, the language and
        // settings buttons, the four tabs, Browse, then the suggestions.
        let order = [
            r#"Name("nav-search")"#,
            r#"Name("nav-most-seeded")"#,
            r#"Name("nav-featured")"#,
            r#"Name("nav-repos")"#,
            r#"Name("nav-issues")"#,
            r#"Name("nav-patches")"#,
            r#"Name("nav-saved")"#,
            r#"Name("language")"#,
            r#"Name("settings-button")"#,
            r#"Name("tab-all")"#,
            r#"Name("tab-repos")"#,
            r#"Name("tab-issues")"#,
            r#"Name("tab-patches")"#,
            r#"Name("browse-latest")"#,
            r#"NamedInteger("suggestion", 0)"#,
            r#"NamedInteger("suggestion", 1)"#,
        ];
        for expected in order {
            cx.simulate_keystrokes("tab");
            assert_eq!(focus_of(&a11y(cx), "gpui_focus"), expected);
        }
        // Enter searches for it, and the keyboard goes to the search box.
        press_enter(cx);
        view.read_with(cx, |this, cx| {
            assert_eq!(this.input_text(cx), "radicle");
            assert_eq!(this.results_query, "radicle");
            assert_eq!(this.results.len(), 3);
        });
        assert_eq!(focus_of(&a11y(cx), "gpui_focus"), r#"Name("text-input")"#);
    }

    #[gpui::test]
    fn escape_and_the_clear_button_empty_the_search_box(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        assert!(cx.debug_bounds("search-clear").is_some());
        assert_eq!(
            spoken(&a11y(cx), r#"Name("search-clear")"#)["label"],
            "Clear search"
        );
        // Esc in the box empties it, and the search with it.
        cx.simulate_keystrokes("escape");
        settle(cx);
        view.read_with(cx, |this, cx| {
            assert_eq!(this.input_text(cx), "");
            assert!(matches!(this.status, Status::Idle));
        });
        assert!(cx.debug_bounds("search-clear").is_none());

        // The button does the same, and keeps the keyboard in the box.
        cx.simulate_input("beta");
        settle(cx);
        click("search-clear", cx);
        view.read_with(cx, |this, cx| assert_eq!(this.input_text(cx), ""));
        assert_eq!(focus_of(&a11y(cx), "gpui_focus"), r#"Name("text-input")"#);

        // In Saved it clears the filter.
        click("nav-saved", cx);
        cx.simulate_keystrokes(&command("k"));
        cx.simulate_input("x");
        settle(cx);
        assert_eq!(
            spoken(&a11y(cx), r#"Name("search-clear")"#)["label"],
            "Clear filter"
        );
    }

    #[gpui::test]
    fn the_language_list_closes_with_escape_and_when_focus_leaves(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        // Focus moves are only reported in the window in front.
        cx.update(|window, _| window.activate_window());
        settle(cx);
        view.update_in(cx, |this, window, cx| {
            window.focus(&this.language_button, cx)
        });
        // Opened from the keyboard, the list has it, on English.
        press_enter(cx);
        view.read_with(cx, |this, _| assert!(this.language_menu));
        assert_eq!(focus_of(&a11y(cx), "gpui_focus"), a11y_language_id(0));
        // Down moves through the languages, not the results.
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(0)));
        assert_eq!(focus_of(&a11y(cx), "gpui_focus"), a11y_language_id(1));
        // Esc closes it and gives the keyboard back to the button.
        cx.simulate_keystrokes("escape");
        settle(cx);
        view.read_with(cx, |this, _| {
            assert!(!this.language_menu);
            // The pane stays open: Esc only closed the list.
            assert_eq!(this.selected, Some(0));
        });
        assert_eq!(focus_of(&a11y(cx), "gpui_focus"), r#"Name("language")"#);

        // Open again, then move the keyboard elsewhere: it closes.
        press_enter(cx);
        view.read_with(cx, |this, _| assert!(this.language_menu));
        cx.simulate_keystrokes(&command("k"));
        settle(cx);
        view.read_with(cx, |this, _| assert!(!this.language_menu));
        assert!(cx.debug_bounds("language-es").is_none());
    }

    /// The accessibility id of the language list's entry `ix`.
    fn a11y_language_id(ix: usize) -> String {
        let lang = i18n::Lang::ALL[ix] as usize;
        format!(r#"NamedInteger("language-item", {lang})"#)
    }

    #[gpui::test]
    fn going_back_to_search_shows_it_as_it_was_without_asking_again(cx: &mut TestAppContext) {
        let (backend, searches) = counted(5_000);
        let (view, cx) = open("alpha", backend, cx);
        assert_eq!(searches.load(Ordering::SeqCst), 1);
        // The last result, scrolled to, open in the pane; the Repos tab.
        click("tab-repos", cx);
        focus_list(&view, cx);
        cx.simulate_keystrokes("escape up");
        settle(cx);
        let list_offset = |view: &Entity<Radar>, cx: &mut VisualTestContext| -> Pixels {
            view.read_with(cx, |this, _| this.scroll.0.borrow().base_handle.offset().y)
        };
        let offset = list_offset(&view, cx);
        assert!(offset < px(-1000.), "{offset:?}");

        click("nav-saved", cx);
        view.read_with(cx, |this, cx| assert_eq!(this.input_text(cx), ""));
        click("nav-repos", cx);
        assert_eq!(searches.load(Ordering::SeqCst), 2);

        click("nav-search", cx);
        assert_eq!(searches.load(Ordering::SeqCst), 2, "asked again");
        view.read_with(cx, |this, cx| {
            assert!(this.view == View::Search);
            assert!(matches!(this.status, Status::Ready));
            assert_eq!(this.input_text(cx), "alpha");
            assert_eq!(this.results.len(), 5_000);
            assert_eq!(this.selected, Some(4999));
            assert!(this.filter == Some(Kind::Repo));
        });
        assert_eq!(list_offset(&view, cx), offset);
        assert!(cx.debug_bounds("row-4999").is_some());
        assert!(cx.debug_bounds("detail").is_some());
        let tree = a11y(cx);
        assert_eq!(
            spoken(&tree, r#"Name("text-input")"#)["label"],
            "Search Radicle"
        );
        assert_eq!(
            spoken(&tree, r#"Name("list-status")"#)["label"],
            r#"Results for "alpha": 5000 results"#
        );
    }

    #[gpui::test]
    fn a_search_left_long_ago_is_shown_and_asked_again(cx: &mut TestAppContext) {
        let (backend, searches) = counted(3);
        let (view, cx) = open("alpha", backend, cx);
        click("nav-saved", cx);
        view.update(cx, |this, _| {
            let snapshot = this.search_snapshot.as_mut().unwrap();
            snapshot.taken = Instant::now()
                .checked_sub(SEARCH_KEPT_FOR + Duration::from_secs(1))
                .unwrap();
        });
        click("nav-search", cx);
        assert_eq!(searches.load(Ordering::SeqCst), 2);
        view.read_with(cx, |this, cx| {
            assert_eq!(this.input_text(cx), "alpha");
            assert_eq!(this.results.len(), 3);
        });
    }

    #[gpui::test]
    fn the_box_says_it_filters_in_saved_and_latest(cx: &mut TestAppContext) {
        let (view, cx) = open("", backend(&Arc::new(AtomicBool::new(true))), cx);
        let label = |cx: &mut VisualTestContext| {
            spoken(&a11y(cx), r#"Name("text-input")"#)["label"].clone()
        };
        assert_eq!(label(cx), "Search Radicle");
        click("nav-saved", cx);
        assert_eq!(label(cx), "Filter saved");
        click("nav-repos", cx);
        assert_eq!(label(cx), "Filter latest repos");
        click("nav-issues", cx);
        assert_eq!(label(cx), "Filter latest issues");
        // A language picked meanwhile keeps the view's own text.
        for lang in i18n::Lang::ALL {
            view.update(cx, |this, cx| this.set_language(lang, cx));
            assert_eq!(label(cx), t!("search.filter_latest_issues"));
            assert_ne!(label(cx), t!("search.placeholder"));
        }
        view.update(cx, |this, cx| this.set_language(i18n::Lang::Es, cx));
        click("nav-saved", cx);
        assert_eq!(label(cx), "Filtrar guardados");
        click("nav-search", cx);
        assert_eq!(label(cx), "Buscar en Radicle");
        i18n::set(i18n::Lang::En);
    }

    #[gpui::test]
    fn a_new_search_keeps_the_earlier_results_dimmed_and_the_result_open(cx: &mut TestAppContext) {
        let (view, cx) = open("", backend(&Arc::new(AtomicBool::new(true))), cx);
        // The first search has nothing to keep: the skeleton shows.
        cx.simulate_input("alpha");
        cx.run_until_parked();
        assert!(cx.debug_bounds("skeleton").is_some());
        settle(cx);
        click("row-1", cx);

        // While the next one waits, the results and the open result stay.
        cx.simulate_keystrokes(&command("k"));
        cx.simulate_input("beta");
        cx.run_until_parked();
        view.read_with(cx, |this, _| {
            assert!(matches!(this.status, Status::Loading));
            assert_eq!(this.results.len(), 3);
            assert_eq!(this.selected, Some(1));
        });
        assert!(cx.debug_bounds("skeleton").is_none());
        assert!(cx.debug_bounds("row-1").is_some());
        assert!(cx.debug_bounds("detail").is_some());
        // Screen readers still hear that a search is running.
        cx.simulate_accessibility_activation();
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let tree: serde_json::Value = serde_json::from_str(
            &cx.update(|window, _| window.debug_a11y_tree_json())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            spoken(&tree, r#"Name("list-status")"#)["label"],
            "Searching…"
        );

        // The answer has the open result too: it stays open.
        settle(cx);
        view.read_with(cx, |this, _| {
            assert!(matches!(this.status, Status::Ready));
            assert_eq!(this.results_query, "beta");
            assert_eq!(this.selected, Some(1));
        });
    }

    #[gpui::test]
    fn a_failed_search_logs_the_host_but_never_the_search(cx: &mut TestAppContext) {
        // A search service and a seed node on this computer where nothing
        // listens: both fail the way an unreachable host does.
        let dead = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let base = format!("http://{dead}");
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.search = Arc::new({
            let base = base.clone();
            move |query| api::query_at(&base, query)
        });
        backend.fallback = Arc::new({
            let nodes = vec![base.clone()];
            move |query, cancel| api::seed_search_at(&nodes, query, cancel)
        });
        let (view, cx) = open("confidential plans", backend, cx);
        let port = format!(":{}", dead.port());
        let logged: Vec<String> = log::captured()
            .into_iter()
            .filter(|line| line.contains("127.0.0.1"))
            .filter(|line| line.contains(&port) || line.starts_with("Search is down"))
            .collect();
        assert!(
            logged.iter().any(|line| line.starts_with("Search is down")),
            "{logged:?}"
        );
        assert!(
            logged
                .iter()
                .any(|line| line.starts_with("The fallback did not answer") && line.contains(&port)),
            "{logged:?}"
        );
        for line in &logged {
            assert!(
                !line.contains("confidential") && !line.contains("q="),
                "{line}"
            );
        }
        // The interface says why, without the address either.
        view.read_with(cx, |this, _| {
            let Status::Failed(failure) = &this.status else {
                panic!("the search should have failed");
            };
            let message = failure.text();
            assert!(message.contains("127.0.0.1"), "{message}");
            assert!(
                !message.contains("confidential") && !message.contains("q="),
                "{message}"
            );
        });
    }

    #[gpui::test]
    fn after_a_crash_the_next_start_says_where_the_log_is(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        let log = std::path::Path::new("logs").join("radar.log");
        view.update(cx, |this, cx| this.say_closed_unexpectedly(&log, cx));
        cx.run_until_parked();
        let shown = view.read_with(cx, |this, _| this.toast.clone()).unwrap();
        assert!(shown.contains(&log.display().to_string()), "{shown}");
        assert_eq!(spoken(&a11y(cx), r#"Name("toast")"#)["role"], "Alert");
        // It stays until it is closed.
        cx.executor().advance_clock(Duration::from_secs(60));
        cx.run_until_parked();
        assert!(view.read_with(cx, |this, _| this.toast.is_some()));
        click("toast-close", cx);
        assert!(view.read_with(cx, |this, _| this.toast.is_none()));
    }

    /// Turns gliding on, as it is outside tests.
    fn glide_on(view: &Entity<Radar>, cx: &mut VisualTestContext) {
        view.update(cx, |this, _| this.smooth = true);
    }

    /// Draws the next frame 16 ms on, as the screen would. Gives how many
    /// frame requests it answered: none when nothing moves.
    fn next_frame(cx: &mut VisualTestContext) -> usize {
        cx.executor().advance_clock(Duration::from_millis(16));
        let asked = cx.update(|window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        asked
    }

    /// Nothing glides, and after what the last draw left, no frame is
    /// asked for.
    fn at_rest(view: &Entity<Radar>, cx: &mut VisualTestContext) {
        view.read_with(cx, |this, _| {
            assert!(!this.pane_smooth.is_moving() && !this.list_smooth.is_moving());
        });
        next_frame(cx);
        assert_eq!(next_frame(cx), 0, "a frame asked for at rest");
    }

    /// Draws frames until nothing moves, with each frame's offset; checks
    /// that at rest no more frames are asked for.
    fn glide_to_rest(
        view: &Entity<Radar>,
        cx: &mut VisualTestContext,
        offset: impl Fn(&Entity<Radar>, &mut VisualTestContext) -> Pixels,
    ) -> Vec<Pixels> {
        let mut seen = Vec::new();
        let moving = |view: &Entity<Radar>, cx: &mut VisualTestContext| {
            view.read_with(cx, |this, _| {
                this.pane_smooth.is_moving() || this.list_smooth.is_moving()
            })
        };
        for _ in 0..60 {
            if !moving(view, cx) {
                let rest = offset(view, cx);
                at_rest(view, cx);
                assert_eq!(offset(view, cx), rest);
                return seen;
            }
            next_frame(cx);
            seen.push(offset(view, cx));
        }
        panic!("still moving after 60 frames: {seen:?}");
    }

    fn list_offset(view: &Entity<Radar>, cx: &mut VisualTestContext) -> Pixels {
        view.read_with(cx, |this, _| this.scroll.0.borrow().base_handle.offset().y)
    }

    /// Turns the mouse wheel by `lines` (negative is down) over `name`.
    fn wheel(name: &'static str, lines: f32, cx: &mut VisualTestContext) {
        let position = cx.debug_bounds(name).unwrap().center();
        cx.simulate_event(gpui::ScrollEvent {
            position,
            delta: gpui::ScrollDelta::Lines(gpui::point(0., lines)),
            ..Default::default()
        });
        cx.run_until_parked();
    }

    fn long_readme() -> Backend {
        with_readme("A paragraph of the README.\n\n".repeat(120))
    }

    /// From one offset to the next, always the same way and never still.
    fn steady(seen: &[Pixels]) -> bool {
        seen.windows(2).all(|pair| pair[1] < pair[0])
    }

    #[gpui::test]
    fn a_wheel_notch_glides_the_pane_to_where_the_jump_would_go(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", long_readme(), cx);
        // Turned off, as with RADAR_SMOOTH_SCROLL=off: one jump, no frames.
        wheel("detail", -3., cx);
        let jump = pane_offset(&view, cx);
        assert!(jump < px(0.), "{jump:?}");
        at_rest(&view, cx);

        view.update(cx, |this, _| {
            this.detail_scroll.set_offset(gpui::point(px(0.), px(0.)))
        });
        settle(cx);
        glide_on(&view, cx);
        wheel("detail", -3., cx);
        assert_eq!(pane_offset(&view, cx), px(0.), "jumped at once");
        let seen = glide_to_rest(&view, cx, pane_offset);
        assert!(seen.len() >= 6, "{seen:?}");
        assert!(steady(&seen), "{seen:?}");
        assert_eq!(seen.last(), Some(&jump));
    }

    #[gpui::test]
    fn wheel_notches_in_a_row_add_up_and_stop_at_the_ends(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", long_readme(), cx);
        // How far one notch jumps with gliding off.
        wheel("detail", -3., cx);
        let notch = -pane_offset(&view, cx);
        wheel("detail", 3., cx);
        assert_eq!(pane_offset(&view, cx), px(0.));
        glide_on(&view, cx);
        // At the top, a notch up goes nowhere and asks for no frames.
        wheel("detail", 3., cx);
        assert_eq!(pane_offset(&view, cx), px(0.));
        at_rest(&view, cx);

        // Three notches, each before the last has ended.
        let mut seen = vec![px(0.)];
        for _ in 0..3 {
            wheel("detail", -3., cx);
            assert_eq!(Some(&pane_offset(&view, cx)), seen.last(), "jumped");
            next_frame(cx);
            seen.push(pane_offset(&view, cx));
        }
        seen.extend(glide_to_rest(&view, cx, pane_offset));
        assert!(steady(&seen), "{seen:?}");
        assert_eq!(seen.last(), Some(&(-notch * 3.)));

        // At the end, a notch down goes nowhere either.
        focus_pane(&view, cx);
        view.update(cx, |this, _| this.smooth = false);
        // The README is laid out as it comes into view, so its end can move
        // on once reached.
        for _ in 0..5 {
            cx.simulate_keystrokes("end");
            settle(cx);
        }
        glide_on(&view, cx);
        let end = pane_end(&view, cx);
        assert_eq!(pane_offset(&view, cx), end);
        wheel("detail", -3., cx);
        assert_eq!(pane_offset(&view, cx), end);
        at_rest(&view, cx);
        assert_eq!(pane_offset(&view, cx), end);
    }

    #[gpui::test]
    fn a_touchpad_moves_the_pane_at_once(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", long_readme(), cx);
        glide_on(&view, cx);
        let position = cx.debug_bounds("detail").unwrap().center();
        cx.simulate_event(gpui::ScrollEvent {
            position,
            delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-37.))),
            ..Default::default()
        });
        cx.run_until_parked();
        assert_eq!(pane_offset(&view, cx), px(-37.));
        at_rest(&view, cx);
        assert_eq!(pane_offset(&view, cx), px(-37.));
    }

    #[gpui::test]
    fn the_scroll_keys_glide_the_pane(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", long_readme(), cx);
        let page = cx.debug_bounds("detail").unwrap().size.height - px(PAGE_OVERLAP);
        glide_on(&view, cx);
        cx.simulate_keystrokes("pagedown");
        cx.run_until_parked();
        assert_eq!(pane_offset(&view, cx), px(0.));
        let seen = glide_to_rest(&view, cx, pane_offset);
        assert!(seen.len() >= 6 && steady(&seen), "{seen:?}");
        assert_eq!(seen.last(), Some(&-page));

        // Two pages in a row go two pages on.
        cx.simulate_keystrokes("pagedown");
        cx.run_until_parked();
        next_frame(cx);
        cx.simulate_keystrokes("pagedown");
        cx.run_until_parked();
        glide_to_rest(&view, cx, pane_offset);
        assert_eq!(pane_offset(&view, cx), -page * 3.);

        // End, Home and Space on the pane glide too.
        focus_pane(&view, cx);
        cx.simulate_keystrokes("end");
        cx.run_until_parked();
        assert_eq!(pane_offset(&view, cx), -page * 3.);
        glide_to_rest(&view, cx, pane_offset);
        assert_eq!(pane_offset(&view, cx), pane_end(&view, cx));
        cx.simulate_keystrokes("home");
        cx.run_until_parked();
        glide_to_rest(&view, cx, pane_offset);
        assert_eq!(pane_offset(&view, cx), px(0.));
        cx.simulate_keystrokes("space");
        cx.run_until_parked();
        assert_eq!(pane_offset(&view, cx), px(0.));
        glide_to_rest(&view, cx, pane_offset);
        assert_eq!(pane_offset(&view, cx), -page);
    }

    #[gpui::test]
    fn another_result_opens_at_the_top_with_no_motion_left(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", long_readme(), cx);
        glide_on(&view, cx);
        wheel("detail", -3., cx);
        wheel("detail", -3., cx);
        next_frame(cx);
        assert!(pane_offset(&view, cx) < px(0.));
        cx.simulate_keystrokes("down");
        settle(cx);
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(1)));
        assert_eq!(pane_offset(&view, cx), px(0.));
        at_rest(&view, cx);
        assert_eq!(pane_offset(&view, cx), px(0.));
    }

    #[gpui::test]
    fn the_result_list_glides_with_the_wheel_and_the_arrows(cx: &mut TestAppContext) {
        let (backend, _) = counting(200, &Arc::new(AtomicBool::new(true)));
        let (view, cx) = open("alpha", backend, cx);
        wheel("results", -3., cx);
        let notch = -list_offset(&view, cx);
        assert!(notch > px(0.));
        wheel("results", 3., cx);
        assert_eq!(list_offset(&view, cx), px(0.));
        glide_on(&view, cx);
        wheel("results", -3., cx);
        assert_eq!(list_offset(&view, cx), px(0.), "jumped at once");
        let seen = glide_to_rest(&view, cx, list_offset);
        assert!(seen.len() >= 6 && steady(&seen), "{seen:?}");
        assert_eq!(seen.last(), Some(&-notch));
        wheel("results", 3., cx);
        glide_to_rest(&view, cx, list_offset);
        assert_eq!(list_offset(&view, cx), px(0.));

        // Down past the bottom of the view glides the list along.
        focus_list(&view, cx);
        let mut moved = Vec::new();
        for _ in 0..40 {
            cx.simulate_keystrokes("down");
            cx.run_until_parked();
            moved.extend(glide_to_rest(&view, cx, list_offset));
        }
        assert!(moved.len() > 6 && steady(&moved), "{moved:?}");
        // The selected row ends in view: gpui's own jump to it has nothing to do.
        let (offset, selected) = view.read_with(cx, |this, _| {
            (this.scroll.0.borrow().base_handle.offset().y, this.selected)
        });
        assert_eq!(selected, Some(40));
        view.update(cx, |this, _| {
            this.scroll.scroll_to_item(40, ScrollStrategy::Nearest)
        });
        settle(cx);
        assert_eq!(list_offset(&view, cx), offset);
        // Up past the top of the view glides it back.
        for _ in 0..40 {
            cx.simulate_keystrokes("up");
            cx.run_until_parked();
            glide_to_rest(&view, cx, list_offset);
        }
        assert_eq!(list_offset(&view, cx), px(0.));
    }

    /// A backend whose search service is up while `search_up` is true, with
    /// the searches and the fallback's answers counted.
    fn counted_outage(
        search_up: &Arc<AtomicBool>,
    ) -> (Backend, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let searches = Arc::new(AtomicUsize::new(0));
        let fallbacks = Arc::new(AtomicUsize::new(0));
        let mut backend = backend(search_up);
        let search = backend.search.clone();
        backend.search = Arc::new({
            let searches = searches.clone();
            move |query| {
                searches.fetch_add(1, Ordering::SeqCst);
                search(query)
            }
        });
        let fallback = backend.fallback.clone();
        backend.fallback = Arc::new({
            let fallbacks = fallbacks.clone();
            move |query, cancel| {
                fallbacks.fetch_add(1, Ordering::SeqCst);
                fallback(query, cancel)
            }
        });
        (backend, searches, fallbacks)
    }

    #[gpui::test]
    fn while_search_is_down_searches_go_to_the_seed_nodes_and_search_is_probed(
        cx: &mut TestAppContext,
    ) {
        let search_up = Arc::new(AtomicBool::new(false));
        let (backend, searches, fallbacks) = counted_outage(&search_up);
        let (view, cx) = open("alpha", backend, cx);
        assert_eq!(searches.load(Ordering::SeqCst), 1);
        assert_eq!(fallbacks.load(Ordering::SeqCst), 1);

        // A new search, minutes later, goes straight to the seed nodes.
        cx.executor().advance_clock(Duration::from_secs(90));
        cx.simulate_keystrokes(&command("k"));
        cx.simulate_input("beta");
        settle(cx);
        assert_eq!(searches.load(Ordering::SeqCst), 1);
        assert_eq!(fallbacks.load(Ordering::SeqCst), 2);

        // The service is asked again in the background two minutes after it
        // went down, then after four more, then after eight more.
        cx.executor().advance_clock(Duration::from_secs(30));
        cx.run_until_parked();
        assert_eq!(searches.load(Ordering::SeqCst), 2);
        cx.executor().advance_clock(Duration::from_secs(3 * 60));
        cx.run_until_parked();
        assert_eq!(searches.load(Ordering::SeqCst), 2);
        cx.executor().advance_clock(Duration::from_secs(60));
        cx.run_until_parked();
        assert_eq!(searches.load(Ordering::SeqCst), 3);
        view.read_with(cx, |this, _| {
            assert!(this.search_down_at.is_some());
            assert!(this.notice.is_some());
        });

        // Once it answers, Radar goes back to it by itself.
        search_up.store(true, Ordering::SeqCst);
        cx.executor().advance_clock(Duration::from_secs(7 * 60));
        cx.run_until_parked();
        assert_eq!(searches.load(Ordering::SeqCst), 3);
        cx.executor().advance_clock(Duration::from_secs(60));
        settle(cx);
        // The probe, then the search on screen asked again.
        assert_eq!(searches.load(Ordering::SeqCst), 5);
        view.read_with(cx, |this, _| {
            assert!(this.search_down_at.is_none());
            assert!(this.notice.is_none());
            assert_eq!(this.results.len(), 3);
            assert_eq!(this.active_query, "beta");
        });

        // No more probes once it is up.
        cx.executor().advance_clock(PROBE_LONGEST * 2);
        cx.run_until_parked();
        assert_eq!(searches.load(Ordering::SeqCst), 5);
    }

    #[gpui::test]
    fn the_probe_waits_no_longer_than_the_longest_wait(cx: &mut TestAppContext) {
        let search_up = Arc::new(AtomicBool::new(false));
        let (backend, searches, _) = counted_outage(&search_up);
        let (view, cx) = open("alpha", backend, cx);
        // 2 + 4 + 8 + 16 minutes: four probes.
        cx.executor().advance_clock(Duration::from_secs(30 * 60));
        cx.run_until_parked();
        assert_eq!(searches.load(Ordering::SeqCst), 5);
        view.read_with(cx, |this, _| assert_eq!(this.probe_wait, PROBE_LONGEST));
        // Then every sixteen minutes.
        cx.executor().advance_clock(PROBE_LONGEST);
        cx.run_until_parked();
        assert_eq!(searches.load(Ordering::SeqCst), 6);
    }

    #[gpui::test]
    fn try_search_again_asks_the_service_at_once(cx: &mut TestAppContext) {
        let search_up = Arc::new(AtomicBool::new(false));
        let (backend, searches, _) = counted_outage(&search_up);
        let (view, cx) = open("alpha", backend, cx);
        assert_eq!(searches.load(Ordering::SeqCst), 1);
        // Still down: it is asked, and the seed nodes answer again.
        click("retry-search", cx);
        assert_eq!(searches.load(Ordering::SeqCst), 2);
        view.read_with(cx, |this, _| {
            assert!(this.search_down_at.is_some());
            assert!(this.notice.is_some());
        });
        // An older planned probe was replaced: only one probe runs.
        cx.executor()
            .advance_clock(PROBE_FIRST + Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!(searches.load(Ordering::SeqCst), 3);
    }

    #[gpui::test]
    fn the_search_on_screen_is_not_asked_again(cx: &mut TestAppContext) {
        let (backend, searches) = counted(3);
        let (view, cx) = open("alpha", backend, cx);
        assert_eq!(searches.load(Ordering::SeqCst), 1);

        // A trailing space, then Enter, on the loaded search.
        cx.simulate_keystrokes("end");
        cx.simulate_input(" ");
        settle(cx);
        cx.simulate_keystrokes("enter");
        settle(cx);
        assert_eq!(searches.load(Ordering::SeqCst), 1);
        view.read_with(cx, |this, _| assert!(matches!(this.status, Status::Ready)));

        // Different text is a new search.
        cx.simulate_input("x");
        settle(cx);
        assert_eq!(searches.load(Ordering::SeqCst), 2);

        // While a search is loading, the same text again does not restart it.
        cx.simulate_keystrokes("backspace");
        cx.run_until_parked();
        cx.simulate_input(" ");
        settle(cx);
        assert_eq!(searches.load(Ordering::SeqCst), 3);

        // After a failure the same text is asked again.
        let failing = Arc::new(AtomicBool::new(true));
        view.update(cx, |this, _| {
            let failing = failing.clone();
            let search = this.backend.search.clone();
            this.backend.search = Arc::new(move |query| {
                if failing.load(Ordering::SeqCst) {
                    Err(api::SearchError::Failed(anyhow::anyhow!("status 400")))
                } else {
                    search(query)
                }
            });
        });
        cx.simulate_input("y");
        settle(cx);
        view.read_with(cx, |this, _| {
            assert!(this.stale.is_some() || matches!(this.status, Status::Failed(_)))
        });
        failing.store(false, Ordering::SeqCst);
        let before = searches.load(Ordering::SeqCst);
        cx.simulate_keystrokes("enter");
        settle(cx);
        assert_eq!(searches.load(Ordering::SeqCst), before + 1);
    }

    // --- Most seeded, Featured and sorting (#149) ---

    /// The titles of the rows on screen, in the order shown.
    fn shown_titles(view: &Entity<Radar>, cx: &mut VisualTestContext) -> Vec<String> {
        view.read_with(cx, |this, cx| {
            this.visible(cx)
                .iter()
                .map(|ix| this.results[*ix].title().to_string())
                .collect()
        })
    }

    #[gpui::test]
    fn most_seeded_works_while_search_is_down_and_shows_seed_counts(cx: &mut TestAppContext) {
        // The search service is down: the seed node's lists still show.
        let (view, cx) = open("", backend(&Arc::new(AtomicBool::new(false))), cx);
        click("nav-most-seeded", cx);
        assert_eq!(shown_titles(&view, cx), ["top", "middle", "tail"]);
        assert!(cx.debug_bounds("seeds-0").is_some());
        let tree = a11y(cx);
        assert_eq!(
            spoken(&tree, r#"Name("list-status")"#)["label"],
            "Most seeded on seed.example: 3 results"
        );
        assert_eq!(
            spoken(&tree, r#"NamedInteger("row", 0)"#)["label"],
            "top, repository, 21 seeds"
        );
        assert_eq!(
            spoken(&tree, r#"Name("sort")"#)["label"],
            "Sort by: Seeders"
        );
        assert!(cx.debug_bounds("unranked-notice").is_none());
        // The web link goes through the node that gave the list.
        click("row-1", cx);
        view.read_with(cx, |this, _| {
            assert_eq!(
                this.selected_link().as_deref(),
                Some("https://radicle.network/nodes/seed.example/rad:zmiddle")
            )
        });
        click("nav-featured", cx);
        let tree = a11y(cx);
        assert_eq!(
            spoken(&tree, r#"Name("list-status")"#)["label"],
            "Featured on seed.example: 2 results"
        );
        assert_eq!(
            spoken(&tree, r#"NamedInteger("row", 1)"#)["label"],
            "busy, repository, 8 seeds"
        );
    }

    #[gpui::test]
    fn search_rows_do_not_show_the_seed_count(cx: &mut TestAppContext) {
        let (_view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        assert!(cx.debug_bounds("seeds-0").is_none());
        let tree = a11y(cx);
        assert_eq!(
            spoken(&tree, r#"NamedInteger("row", 0)"#)["label"],
            "alpha, repository"
        );
    }

    #[gpui::test]
    fn a_node_that_did_not_rank_its_answer_is_named(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.most_seeded = Arc::new(|_| {
            Ok(api::SeedList {
                results: vec![seeded("high", 7), seeded("low", 1)],
                node: "rosa.example".to_string(),
                ordered: false,
            })
        });
        let (_view, cx) = open("", backend, cx);
        click("nav-most-seeded", cx);
        let tree = a11y(cx);
        let notice = spoken(&tree, r#"Name("unranked-notice")"#);
        assert_eq!(notice["role"], "Status");
        assert!(
            notice["label"]
                .as_str()
                .unwrap()
                .starts_with("rosa.example did not rank its answer by seeders")
        );
    }

    #[gpui::test]
    fn a_failed_list_says_why_and_try_again_asks_again(cx: &mut TestAppContext) {
        let up = Arc::new(AtomicBool::new(false));
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        let fallback = backend.most_seeded.clone();
        backend.most_seeded = Arc::new({
            let up = up.clone();
            move |cancel| {
                if up.load(Ordering::SeqCst) {
                    fallback(cancel)
                } else {
                    Err(anyhow::anyhow!("No seed node answered: a.example is down"))
                }
            }
        });
        let (view, cx) = open("", backend, cx);
        click("nav-most-seeded", cx);
        let tree = a11y(cx);
        assert!(
            spoken(&tree, r#"Name("search-error")"#)["label"]
                .as_str()
                .unwrap()
                .contains("a.example is down")
        );
        up.store(true, Ordering::SeqCst);
        click("retry", cx);
        assert_eq!(shown_titles(&view, cx), ["top", "middle", "tail"]);
    }

    #[gpui::test]
    fn sorting_orders_what_is_shown_without_a_request_and_keeps_the_selection(
        cx: &mut TestAppContext,
    ) {
        let asked = Arc::new(AtomicUsize::new(0));
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        let featured = backend.featured.clone();
        backend.featured = Arc::new({
            let asked = asked.clone();
            move |cancel| {
                asked.fetch_add(1, Ordering::SeqCst);
                featured(cancel)
            }
        });
        let (view, cx) = open("", backend, cx);
        click("nav-featured", cx);
        assert_eq!(shown_titles(&view, cx), ["pinned", "busy"]);
        click("row-0", cx);
        // Start a glide, as a wheel notch would.
        view.update(cx, |this, cx| {
            let now = cx.background_executor().now();
            this.list_smooth.glide(px(0.), px(-40.), px(-400.), now);
        });

        click("sort", cx);
        click("sort-issues", cx);
        assert_eq!(shown_titles(&view, cx), ["busy", "pinned"]);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
        view.read_with(cx, |this, _| {
            // Still the same result, now in second place.
            assert_eq!(this.selected, Some(0));
            assert!(!this.sort_menu);
            assert!(!this.list_smooth.is_moving());
        });
        let tree = a11y(cx);
        assert_eq!(
            spoken(&tree, r#"NamedInteger("row", 0)"#)["position_in_set"],
            2
        );
        assert_eq!(
            spoken(&tree, r#"Name("list-status")"#)["label"],
            "Featured on seed.example: 2 results, sorted by Open issues"
        );

        click("sort", cx);
        click("sort-patches", cx);
        assert_eq!(shown_titles(&view, cx), ["pinned", "busy"]);
        click("sort", cx);
        click("sort-name", cx);
        assert_eq!(shown_titles(&view, cx), ["busy", "pinned"]);
        click("sort", cx);
        click("sort-default", cx);
        assert_eq!(shown_titles(&view, cx), ["pinned", "busy"]);
        assert_eq!(asked.load(Ordering::SeqCst), 1);
    }

    #[gpui::test]
    fn issues_and_patches_sort_after_the_repositories_by_seeders(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.search = Arc::new(|_| {
            Ok(vec![
                issue_in("rad:zalpha", "aa11", "Crash"),
                seeded("few", 1),
                patch_in("rad:zalpha", "bb22", "Fix"),
                seeded("many", 9),
            ])
        });
        let (view, cx) = open("alpha", backend, cx);
        view.update(cx, |this, cx| this.set_sort(Sort::Seeders, cx));
        assert_eq!(shown_titles(&view, cx), ["many", "few", "Crash", "Fix"]);
    }

    #[gpui::test]
    fn each_view_keeps_its_own_sort(cx: &mut TestAppContext) {
        let (view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        click("nav-featured", cx);
        click("sort", cx);
        click("sort-name", cx);
        click("nav-search", cx);
        view.read_with(cx, |this, _| assert_eq!(this.sort(), Sort::Default));
        assert_eq!(shown_titles(&view, cx), ["alpha", "beta", "gamma"]);
        click("nav-most-seeded", cx);
        view.read_with(cx, |this, _| assert_eq!(this.sort(), Sort::Seeders));
        click("nav-featured", cx);
        view.read_with(cx, |this, _| assert_eq!(this.sort(), Sort::Name));
        assert_eq!(shown_titles(&view, cx), ["busy", "pinned"]);
    }

    #[gpui::test]
    fn the_sort_list_works_from_the_keyboard(cx: &mut TestAppContext) {
        let (view, cx) = open("", backend(&Arc::new(AtomicBool::new(true))), cx);
        // Focus moves are only reported in the window in front.
        cx.update(|window, _| window.activate_window());
        click("nav-featured", cx);
        let focused = |view: &Entity<Radar>, cx: &mut VisualTestContext| {
            view.update_in(cx, |this, window, _| {
                (
                    this.sort_button.is_focused(window),
                    this.sort_items
                        .iter()
                        .position(|item| item.is_focused(window)),
                )
            })
        };
        view.update_in(cx, |this, window, cx| window.focus(&this.sort_button, cx));
        press_enter(cx);
        // It opens on the sort in use, and Up and Down move.
        assert_eq!(focused(&view, cx), (false, Some(0)));
        let tree = a11y(cx);
        let first = tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .find(|node| node["aria"]["label"] == "Pinned order")
            .unwrap();
        assert_eq!(first["aria"]["role"], "MenuItemRadio");
        assert_eq!(first["aria"]["toggled"], "True");
        assert_eq!(spoken(&tree, r#"Name("sort")"#)["expanded"], true);
        cx.simulate_keystrokes("down");
        assert_eq!(focused(&view, cx), (false, Some(1)));
        cx.simulate_keystrokes("up up");
        assert_eq!(focused(&view, cx).1, Some(4));
        cx.simulate_keystrokes("down down");
        press_enter(cx);
        view.read_with(cx, |this, _| {
            assert_eq!(this.sort(), Sort::Seeders);
            assert!(!this.sort_menu);
        });
        assert_eq!(focused(&view, cx), (true, None));
        assert_eq!(shown_titles(&view, cx), ["busy", "pinned"]);

        // Esc closes it and gives the keyboard back to the button.
        press_enter(cx);
        view.read_with(cx, |this, _| assert!(this.sort_menu));
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        view.read_with(cx, |this, _| assert!(!this.sort_menu));
        assert_eq!(focused(&view, cx), (true, None));
        // So does moving the focus away.
        press_enter(cx);
        view.update_in(cx, |this, window, cx| {
            window.focus(&this.input.focus_handle(cx), cx)
        });
        settle(cx);
        view.read_with(cx, |this, _| assert!(!this.sort_menu));
        assert!(cx.debug_bounds("sort-name").is_none());
    }

    /// 40 repositories, most seeded first, and a fake history that dates
    /// `r07` at 7 seconds after 1970: later ones are newer.
    fn dated(calls: &Arc<std::sync::Mutex<Vec<String>>>) -> Backend {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.most_seeded = Arc::new(|_| {
            Ok(api::SeedList {
                results: (0..40)
                    .map(|n| seeded(&format!("r{n:02}"), 100 - n))
                    .collect(),
                node: "seed.example".to_string(),
                ordered: true,
            })
        });
        let calls = calls.clone();
        backend.last_commit = Arc::new(move |rid: &str, _| {
            calls.lock().unwrap().push(rid.to_string());
            Ok(rid.strip_prefix("rad:zr").and_then(|n| n.parse().ok()))
        });
        backend
    }

    #[gpui::test]
    fn recently_updated_dates_the_first_thirty_one_by_one_and_keeps_them_a_day(
        cx: &mut TestAppContext,
    ) {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (view, cx) = open("", dated(&calls), cx);
        click("nav-most-seeded", cx);
        assert!(calls.lock().unwrap().is_empty());
        click("sort", cx);
        click("sort-updated", cx);
        // One request for each of the first 30, in the list's order.
        let expected: Vec<String> = (0..30).map(|n| format!("rad:zr{n:02}")).collect();
        assert_eq!(*calls.lock().unwrap(), expected);
        let titles = shown_titles(&view, cx);
        assert_eq!(&titles[..3], ["r29", "r28", "r27"]);
        // The ones without a date follow, most seeded first.
        assert_eq!(&titles[29..32], ["r00", "r30", "r31"]);
        let tree = a11y(cx);
        assert_eq!(
            spoken(&tree, r#"Name("list-status")"#)["label"],
            "Recently updated: the 30 most seeded on seed.example: 40 results, sorted by Recently updated"
        );
        assert!(
            spoken(&tree, r#"NamedInteger("row", 29)"#)["label"]
                .as_str()
                .unwrap()
                .starts_with("r29, repository, 71 seeds, updated ")
        );

        // Within the day the dates are not asked for again.
        click("nav-search", cx);
        click("nav-most-seeded", cx);
        view.read_with(cx, |this, _| assert_eq!(this.sort(), Sort::Updated));
        assert_eq!(calls.lock().unwrap().len(), 30);
        assert_eq!(&shown_titles(&view, cx)[..1], ["r29"]);

        // A day later they are.
        cx.executor()
            .advance_clock(DATE_KEPT_FOR + Duration::from_secs(1));
        click("nav-search", cx);
        click("nav-most-seeded", cx);
        assert_eq!(calls.lock().unwrap().len(), 60);
    }

    #[gpui::test]
    fn leaving_most_seeded_stops_fetching_dates(cx: &mut TestAppContext) {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (view, cx) = open("", dated(&calls), cx);
        click("nav-most-seeded", cx);
        view.update(cx, |this, cx| {
            this.set_sort(Sort::Updated, cx);
            assert!(this.dates_loading);
            this.set_view(View::Featured, cx);
            assert!(!this.dates_loading);
            // Most seeded opens by seeders again, for the part below.
            this.sorts.clear();
        });
        settle(cx);
        assert!(calls.lock().unwrap().is_empty());
        // So does choosing another sort.
        click("nav-most-seeded", cx);
        view.update(cx, |this, cx| {
            this.set_sort(Sort::Updated, cx);
            this.set_sort(Sort::Name, cx);
        });
        settle(cx);
        assert!(calls.lock().unwrap().is_empty());
    }

    #[gpui::test]
    fn the_new_texts_follow_a_language_switch(cx: &mut TestAppContext) {
        let (view, cx) = open("", backend(&Arc::new(AtomicBool::new(true))), cx);
        click("nav-most-seeded", cx);
        view.update(cx, |this, cx| this.set_language(i18n::Lang::Es, cx));
        let tree = a11y(cx);
        assert_eq!(
            spoken(&tree, r#"Name("nav-most-seeded")"#)["label"],
            "Con más semillas"
        );
        assert_eq!(
            spoken(&tree, r#"Name("list-status")"#)["label"],
            "Con más semillas en seed.example: 3 resultados"
        );
        assert_eq!(
            spoken(&tree, r#"NamedInteger("row", 0)"#)["label"],
            "top, repositorio, 21 semillas"
        );
        assert_eq!(
            spoken(&tree, r#"Name("sort")"#)["label"],
            "Ordenar por: Semillas"
        );
        i18n::set(i18n::Lang::En);
    }

    /// Saves these results in the index file, as rad-meta would.
    fn save_outside(path: &std::path::Path, names: &[&str]) {
        let mut index = LocalIndex::load_from(path).unwrap_or_default();
        for name in names {
            index.set(&repo(name), true);
        }
        index.save_to(path).unwrap();
    }

    fn titles(view: &Entity<Radar>, cx: &mut VisualTestContext) -> Vec<String> {
        view.read_with(cx, |this, _| {
            this.results
                .iter()
                .map(|result| result.title().to_string())
                .collect()
        })
    }

    #[gpui::test]
    fn opening_saved_reads_the_index_again(cx: &mut TestAppContext) {
        let backend = backend(&Arc::new(AtomicBool::new(true)));
        let index_path = backend.index_path.clone();
        save_outside(&index_path, &["beta"]);
        let (view, cx) = open("", backend, cx);
        click("nav-saved", cx);
        assert_eq!(titles(&view, cx), ["beta"]);

        // rad-meta saves one while Radar is open: the next visit shows it.
        save_outside(&index_path, &["gamma"]);
        click("nav-search", cx);
        click("nav-saved", cx);
        assert_eq!(titles(&view, cx), ["beta", "gamma"]);
        view.read_with(cx, |this, _| assert!(this.saved.contains(&repo("gamma"))));

        // A file damaged meanwhile leaves the list as it was and says why,
        // until the message is closed.
        std::fs::write(&index_path, "{\"entries\": {").unwrap();
        click("nav-search", cx);
        click("nav-saved", cx);
        assert_eq!(titles(&view, cx), ["beta", "gamma"]);
        cx.executor().advance_clock(Duration::from_secs(60));
        settle(cx);
        view.read_with(cx, |this, _| {
            assert!(this.toast.as_ref().unwrap().contains(".bad"));
            assert!(matches!(this.toast_action, ToastAction::Close));
        });
        std::fs::remove_file(&index_path).ok();
        std::fs::remove_file(index_path.with_file_name(format!(
            "{}.bad",
            index_path.file_name().unwrap().to_string_lossy()
        )))
        .ok();
    }

    #[gpui::test]
    fn a_saved_repository_catches_up_with_its_node(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        let detail = backend.detail.clone();
        backend.detail = Arc::new(move |rid, cancel| {
            let mut detail = detail(rid, cancel)?;
            detail.name = Some(format!("{rid} now"));
            detail.description = Some("What it is now".to_string());
            detail.updated = Some(1_700_000_000);
            Ok(detail)
        });
        let index_path = backend.index_path.clone();
        // Saved long ago, with a field Radar doesn't know.
        std::fs::write(
            &index_path,
            r#"{"entries":{"rad:zbeta":{"type":"repo","rid":"rad:zbeta","name":"alpha","description":"Old","timestamp":5,"note":"kept"}},"nodes":[]}"#,
        )
        .unwrap();
        let (view, cx) = open("alpha", backend, cx);
        click("row-1", cx);
        let file: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&index_path).unwrap()).unwrap();
        let entry = &file["entries"]["rad:zbeta"];
        assert_eq!(entry["name"], "rad:zbeta now");
        assert_eq!(entry["description"], "What it is now");
        assert_eq!(entry["timestamp"], 1_700_000_000);
        assert_eq!(entry["note"], "kept");
        assert_eq!(file["nodes"], serde_json::json!([]));
        // A repository that isn't saved is not added.
        let before = std::fs::read(&index_path).unwrap();
        click("row-2", cx);
        assert_eq!(std::fs::read(&index_path).unwrap(), before);
        // Saved shows the new name.
        click("nav-saved", cx);
        assert_eq!(titles(&view, cx), ["rad:zbeta now"]);
        std::fs::remove_file(index_path).ok();
    }

    #[gpui::test]
    fn removing_in_saved_takes_the_row_out_and_undo_puts_it_back(cx: &mut TestAppContext) {
        let backend = backend(&Arc::new(AtomicBool::new(true)));
        let index_path = backend.index_path.clone();
        save_outside(&index_path, &["beta", "gamma", "omega"]);
        let (view, cx) = open("", backend, cx);
        click("nav-saved", cx);
        click("row-1", cx);
        click("save", cx);
        // The row leaves at once, and nothing else is selected.
        assert_eq!(titles(&view, cx), ["beta", "omega"]);
        view.read_with(cx, |this, _| assert_eq!(this.selected, None));
        assert!(
            !LocalIndex::load_from(&index_path)
                .unwrap()
                .contains(&repo("gamma"))
        );
        let tree = a11y(cx);
        assert_eq!(spoken(&tree, r#"Name("toast")"#)["role"], "Alert");
        let undo = spoken(&tree, r#"Name("toast-undo")"#);
        assert_eq!(
            (undo["role"].as_str(), undo["label"].as_str()),
            (Some("Button"), Some("Undo"))
        );

        // It stays longer than a plain message, then goes.
        cx.executor().advance_clock(TOAST_TIME * 2);
        cx.run_until_parked();
        assert!(cx.debug_bounds("toast-undo").is_some());
        click("toast-undo", cx);
        assert_eq!(titles(&view, cx), ["beta", "gamma", "omega"]);
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(1)));
        assert!(
            LocalIndex::load_from(&index_path)
                .unwrap()
                .contains(&repo("gamma"))
        );

        // From the keyboard: Ctrl D removes, Ctrl Z brings it back.
        cx.simulate_keystrokes(&command("d"));
        settle(cx);
        assert_eq!(titles(&view, cx), ["beta", "omega"]);
        cx.simulate_keystrokes(&command("z"));
        settle(cx);
        assert_eq!(titles(&view, cx), ["beta", "gamma", "omega"]);

        // Left alone, the Undo goes after a while.
        cx.simulate_keystrokes(&command("d"));
        settle(cx);
        cx.executor().advance_clock(UNDO_TIME);
        cx.run_until_parked();
        assert!(cx.debug_bounds("toast-undo").is_none());
        cx.simulate_keystrokes(&command("z"));
        settle(cx);
        assert_eq!(titles(&view, cx), ["beta", "omega"]);
        std::fs::remove_file(index_path).ok();
    }

    #[gpui::test]
    fn undo_stays_while_the_keyboard_is_on_it(cx: &mut TestAppContext) {
        let backend = backend(&Arc::new(AtomicBool::new(true)));
        let index_path = backend.index_path.clone();
        let (view, cx) = open("alpha", backend, cx);
        cx.simulate_keystrokes(&command("d"));
        settle(cx);
        cx.simulate_keystrokes(&command("d"));
        settle(cx);
        // Shift Tab from the search box reaches it.
        for _ in 0..40 {
            if focus_of(&a11y(cx), "gpui_focus") == r#"Name("toast-undo")"# {
                break;
            }
            cx.simulate_keystrokes("shift-tab");
        }
        assert_eq!(focus_of(&a11y(cx), "gpui_focus"), r#"Name("toast-undo")"#);
        cx.executor().advance_clock(UNDO_TIME * 3);
        cx.run_until_parked();
        assert!(cx.debug_bounds("toast-undo").is_some());
        press_enter(cx);
        view.read_with(cx, |this, _| assert!(this.saved.contains(&repo("alpha"))));
        assert!(
            LocalIndex::load_from(&index_path)
                .unwrap()
                .contains(&repo("alpha"))
        );
        std::fs::remove_file(index_path).ok();
    }

    #[gpui::test]
    fn a_problem_stays_until_closed_with_its_button_or_esc(cx: &mut TestAppContext) {
        let backend = backend(&Arc::new(AtomicBool::new(true)));
        let index_path = backend.index_path.clone();
        let backup = index_path.with_file_name(format!(
            "{}.bad",
            index_path.file_name().unwrap().to_string_lossy()
        ));
        std::fs::write(&index_path, "{\"entries\": {").unwrap();
        let (view, cx) = open("", backend, cx);
        cx.executor().advance_clock(Duration::from_secs(60));
        settle(cx);
        assert!(view.read_with(cx, |this, _| this.toast.is_some()));
        assert_eq!(
            spoken(&a11y(cx), r#"Name("toast-close")"#)["label"],
            "Close"
        );
        // Esc in the empty search box closes it.
        cx.simulate_keystrokes("escape");
        settle(cx);
        assert!(view.read_with(cx, |this, _| this.toast.is_none()));

        // A failed save says so the same way.
        std::fs::remove_file(&index_path).ok();
        cx.simulate_input("alpha");
        settle(cx);
        click("row-0", cx);
        std::fs::write(&index_path, "{\"entries\": {").unwrap();
        click("save", cx);
        cx.executor().advance_clock(Duration::from_secs(60));
        settle(cx);
        view.read_with(cx, |this, _| {
            assert!(matches!(this.toast_action, ToastAction::Close));
            assert!(!this.saved.contains(&repo("alpha")));
        });
        click("toast-close", cx);
        assert!(view.read_with(cx, |this, _| this.toast.is_none()));
        std::fs::remove_file(index_path).ok();
        std::fs::remove_file(backup).ok();
    }

    #[gpui::test]
    fn web_links_go_through_the_node_that_answered(cx: &mut TestAppContext) {
        let search_up = Arc::new(AtomicBool::new(true));
        let mut backend = backend(&search_up);
        let detail = backend.detail.clone();
        backend.detail = Arc::new(move |rid, cancel| {
            let mut detail = detail(rid, cancel)?;
            detail.node = Some("rosa.example".to_string());
            Ok(detail)
        });
        let (view, cx) = open("alpha", backend, cx);
        click("copy-link", cx);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("https://radicle.network/nodes/rosa.example/rad:zalpha")
        );
        cx.simulate_keystrokes(&command("o"));
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://radicle.network/nodes/rosa.example/rad:zalpha")
        );

        // Results from a seed node, before their detail is in, go through it.
        search_up.store(false, Ordering::SeqCst);
        view.update(cx, |this, cx| {
            this.backend.detail = Arc::new(|_, _| Err(anyhow::anyhow!("not now")));
            this.details.clear();
            this.retry(cx);
        });
        settle(cx);
        click("row-0", cx);
        click("copy-link", cx);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("https://radicle.network/nodes/seed.example/rad:zseeded")
        );
    }

    /// A backend that keeps recent searches in a fresh temporary folder, and
    /// finds nothing for "nothing".
    fn history_backend() -> (Backend, std::path::PathBuf) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        let dir = std::env::temp_dir().join(format!(
            "radar-test-recent-{}-{}",
            std::process::id(),
            NEXT_INDEX_FILE.fetch_add(1, Ordering::SeqCst)
        ));
        let path = dir.join("recent.json");
        backend.recent_path = Some(path.clone());
        let search = backend.search.clone();
        backend.search = Arc::new(move |query| {
            if query == "nothing" {
                Ok(Vec::new())
            } else {
                search(query)
            }
        });
        (backend, path)
    }

    fn on_disk(path: &std::path::Path) -> Vec<String> {
        Recent::load(path).searches
    }

    #[gpui::test]
    fn searches_that_found_something_are_remembered_newest_first(cx: &mut TestAppContext) {
        let (backend, path) = history_backend();
        let (view, cx) = open("alpha", backend, cx);
        assert_eq!(on_disk(&path), vec!["alpha"]);

        // Typing on, the longer search takes the shorter one's place.
        cx.simulate_keystrokes("escape");
        cx.simulate_input("hea");
        settle(cx);
        cx.simulate_input("rtwood");
        settle(cx);
        assert_eq!(on_disk(&path), vec!["heartwood", "alpha"]);

        // A search that finds nothing is not kept.
        cx.simulate_keystrokes("escape");
        cx.simulate_input("nothing");
        settle(cx);
        assert_eq!(on_disk(&path), vec!["heartwood", "alpha"]);

        // An older search asked again moves to the top, once.
        cx.simulate_keystrokes("escape");
        cx.simulate_input("alpha");
        settle(cx);
        assert_eq!(on_disk(&path), vec!["alpha", "heartwood"]);

        // A refining search made long after is a search of its own.
        view.update(cx, |this, _| {
            let (last, _) = this.last_recorded.clone().unwrap();
            this.last_recorded = Some((last, Instant::now() - RECENT_REFINE_TIME * 2));
        });
        cx.simulate_input("bet");
        settle(cx);
        assert_eq!(on_disk(&path), vec!["alphabet", "alpha", "heartwood"]);

        // The Latest views ask too, but are not searches the user made.
        click("nav-repos", cx);
        assert_eq!(on_disk(&path), vec!["alphabet", "alpha", "heartwood"]);
        view.read_with(cx, |this, _| {
            assert_eq!(this.recent.searches, on_disk(&path));
        });
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[gpui::test]
    fn the_start_screen_offers_the_recent_searches_with_a_clear_link(cx: &mut TestAppContext) {
        let (backend, path) = history_backend();
        let mut kept = Recent::default();
        kept.push("one", None);
        kept.push("two", None);
        kept.save(&path).unwrap();
        let (view, cx) = open("", backend, cx);
        // The recent searches stand in for the fixed ones, newest first.
        assert!(cx.debug_bounds("suggestion-0").is_none());
        let tree = a11y(cx);
        let chip = spoken(&tree, r#"NamedInteger("recent", 0)"#);
        assert_eq!(chip["role"], "Button");
        assert_eq!(chip["label"], "Search for two");
        assert_eq!(
            spoken(&tree, r#"NamedInteger("recent", 1)"#)["label"],
            "Search for one"
        );
        assert_eq!(
            spoken(&tree, r#"Name("recent-clear")"#)["label"],
            "Clear recent searches"
        );

        // A chip searches again.
        click("recent-1", cx);
        view.read_with(cx, |this, cx| {
            assert_eq!(this.input_text(cx), "one");
            assert_eq!(this.results.len(), 3);
        });
        assert_eq!(on_disk(&path), vec!["one", "two"]);

        // Clear, reached with the keyboard, removes the file and brings the
        // fixed suggestions back.
        cx.simulate_keystrokes("escape");
        settle(cx);
        for _ in 0..30 {
            if focus_of(&a11y(cx), "gpui_focus") == r#"Name("recent-clear")"# {
                break;
            }
            cx.simulate_keystrokes("tab");
        }
        press_enter(cx);
        assert!(!path.exists());
        assert!(cx.debug_bounds("recent-0").is_none());
        assert!(cx.debug_bounds("recent-clear").is_none());
        assert!(cx.debug_bounds("suggestion-0").is_some());
        assert_eq!(focus_of(&a11y(cx), "gpui_focus"), r#"Name("text-input")"#);
        view.read_with(cx, |this, _| assert!(this.recent.searches.is_empty()));
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[gpui::test]
    fn up_in_the_empty_search_box_steps_back_through_recent_searches(cx: &mut TestAppContext) {
        let (backend, path) = history_backend();
        let mut kept = Recent::default();
        for search in ["one", "two", "three"] {
            kept.push(search, None);
        }
        kept.save(&path).unwrap();
        let (view, cx) = open("", backend, cx);
        let text = |view: &Entity<Radar>, cx: &mut VisualTestContext| {
            view.read_with(cx, |this, cx| this.input_text(cx))
        };

        cx.simulate_keystrokes("up");
        settle(cx);
        assert_eq!(text(&view, cx), "three");
        view.read_with(cx, |this, _| {
            assert_eq!(this.results_query, "three");
            assert_eq!(this.selected, None);
        });
        // Each Up goes one further back, and the oldest stays.
        cx.simulate_keystrokes("up");
        assert_eq!(text(&view, cx), "two");
        cx.simulate_keystrokes("up");
        assert_eq!(text(&view, cx), "one");
        cx.simulate_keystrokes("up");
        assert_eq!(text(&view, cx), "one");
        settle(cx);
        // Only the searches that were answered moved up: the first, then
        // the one the stepping stopped on.
        assert_eq!(on_disk(&path), vec!["one", "three", "two"]);

        // Down goes into the results, and Up then moves there as before.
        cx.simulate_keystrokes("down");
        cx.simulate_keystrokes("down");
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(1)));
        cx.simulate_keystrokes("up");
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(0)));
        assert_eq!(text(&view, cx), "one");

        // Typed text is left alone: Up moves in the list.
        cx.simulate_keystrokes("escape");
        cx.simulate_input("beta");
        settle(cx);
        cx.simulate_keystrokes("up");
        assert_eq!(text(&view, cx), "beta");
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(2)));
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[gpui::test]
    fn with_history_off_nothing_is_kept_and_nothing_deleted_until_clear(cx: &mut TestAppContext) {
        let (mut backend, path) = history_backend();
        backend.keep_history = false;
        // Nothing on disk: nothing is written.
        let (_view, cx) = open("alpha", backend.clone(), cx);
        assert!(!path.exists());
        assert!(!path.parent().unwrap().exists());

        // A list from before stays as it was, and is offered so it can be
        // cleared.
        let mut kept = Recent::default();
        kept.push("old", None);
        kept.save(&path).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        let (_view, cx) = cx.add_window_view(|window, cx| Radar::new("beta", backend, window, cx));
        settle(cx);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
        cx.simulate_keystrokes("escape");
        settle(cx);
        assert!(cx.debug_bounds("recent-0").is_some());
        click("recent-clear", cx);
        assert!(!path.exists());
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    // --- Reader tools ---

    #[gpui::test]
    fn a_relative_link_in_the_readme_opens_the_file_on_the_web(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        // The README came from this node, so its links go through it.
        backend.detail = Arc::new(|_, _| {
            Ok(api::RepoDetail {
                readme: Some(api::Readme {
                    name: "README.md".to_string(),
                    content: "[the guide](docs/guide.md) and more words".to_string(),
                }),
                node: Some("seed.example".to_string()),
                ..Default::default()
            })
        });
        let (_, cx) = open("alpha", backend, cx);
        let text = cx.debug_bounds("md-text").unwrap();
        cx.simulate_click(
            gpui::point(text.left() + px(10.), text.top() + px(5.)),
            Modifiers::default(),
        );
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://radicle.network/nodes/seed.example/rad:zalpha/tree/docs/guide.md")
        );
    }

    /// The copy buttons of the code blocks drawn, as screen readers see them.
    fn code_copy_buttons(cx: &mut VisualTestContext) -> Vec<serde_json::Value> {
        let tree = a11y(cx);
        tree["nodes"]
            .as_object()
            .unwrap()
            .values()
            .filter(|node| node["element_id"] == r#"Name("code-copy")"#)
            .map(|node| node["aria"].clone())
            .collect()
    }

    #[gpui::test]
    fn a_code_block_copies_all_of_itself(cx: &mut TestAppContext) {
        let (_, cx) = open(
            "alpha",
            with_readme("Run:\n\n```sh\ncargo run\n  --release\n```\n".to_string()),
            cx,
        );
        let buttons = code_copy_buttons(cx);
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0]["role"], "Button");
        assert_eq!(buttons[0]["label"], "Copy code");
        click("code-copy", cx);
        assert_eq!(
            cx.read_from_clipboard()
                .and_then(|item| item.text())
                .as_deref(),
            Some("cargo run\n  --release")
        );
        // It says so for a moment, then is the copy button again.
        assert_eq!(code_copy_buttons(cx)[0]["label"], "Code copied");
        cx.executor().advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert_eq!(code_copy_buttons(cx)[0]["label"], "Copy code");
    }

    #[gpui::test]
    fn a_long_code_block_drawn_in_parts_has_one_button_for_all_of_it(cx: &mut TestAppContext) {
        let code: String = (0..250).map(|n| format!("line {n}\n")).collect();
        let (view, cx) = open("alpha", with_readme(format!("```\n{code}```\n")), cx);
        view.read_with(cx, |this, cx| {
            let drawn = readme_document(this).read(cx).drawn();
            assert!(drawn.len() >= 2, "{drawn:?}");
        });
        assert_eq!(code_copy_buttons(cx).len(), 1);
        click("code-copy", cx);
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some(code.trim_end().to_string())
        );
    }

    #[gpui::test]
    fn ctrl_plus_minus_and_zero_size_the_reading_text_and_it_is_kept(cx: &mut TestAppContext) {
        let path = std::env::temp_dir()
            .join(format!(
                "radar-text-size-{}-{}",
                std::process::id(),
                NEXT_INDEX_FILE.fetch_add(1, Ordering::SeqCst)
            ))
            .join("text-size");
        let mut backend = with_readme("A paragraph of the README.".to_string());
        backend.text_size_path = Some(path.clone());
        let (_view, cx) = open("alpha", backend.clone(), cx);
        let height = |cx: &mut VisualTestContext| cx.debug_bounds("md-text").unwrap().size.height;
        let normal = height(cx);
        cx.simulate_keystrokes(&command("="));
        settle(cx);
        assert_eq!(markdown::text_scale(), 1.1);
        cx.simulate_keystrokes(&command("="));
        settle(cx);
        assert_eq!(markdown::text_scale(), 1.25);
        assert!(height(cx) > normal, "{:?} after {normal:?}", height(cx));
        assert_eq!(read_text_size(&path), Some(1.25));
        cx.simulate_keystrokes(&command("-"));
        settle(cx);
        assert_eq!(markdown::text_scale(), 1.1);
        cx.simulate_keystrokes(&command("0"));
        settle(cx);
        assert_eq!(markdown::text_scale(), 1.);
        assert_eq!(height(cx), normal);
        // Smaller stops at the smallest size.
        for _ in 0..20 {
            cx.simulate_keystrokes(&command("-"));
        }
        settle(cx);
        assert_eq!(markdown::text_scale(), markdown::TEXT_SCALES[0]);
        assert_eq!(read_text_size(&path), Some(markdown::TEXT_SCALES[0]));

        // The next start reads it back.
        markdown::set_text_scale(1.);
        let (_, cx) = cx.add_window_view(|window, cx| Radar::new("", backend, window, cx));
        settle(cx);
        assert_eq!(markdown::text_scale(), markdown::TEXT_SCALES[0]);
        markdown::set_text_scale(1.);
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[gpui::test]
    fn less_motion_stops_the_loading_pulse_and_the_glide(cx: &mut TestAppContext) {
        let (view, cx) = open("", backend(&Arc::new(AtomicBool::new(true))), cx);
        cx.simulate_input("alpha");
        cx.run_until_parked();
        assert!(cx.debug_bounds("skeleton-pulse-0").is_some());
        settle(cx);

        cx.update(|_, cx| cx.set_reduce_motion(true));
        cx.simulate_keystrokes(&command("k"));
        cx.simulate_input("beta");
        view.update(cx, |this, cx| this.clear_results(cx));
        cx.simulate_input("x");
        cx.run_until_parked();
        assert!(cx.debug_bounds("skeleton").is_some());
        assert!(cx.debug_bounds("skeleton-pulse-0").is_none());
        // Scrolling does not glide either, even where it is turned on.
        view.update(cx, |this, cx| {
            this.smooth = true;
            assert!(!this.smooth_on(cx));
        });
    }

    // --- Settings ---

    fn temp_dir(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "radar-{name}-{}-{}",
            std::process::id(),
            NEXT_INDEX_FILE.fetch_add(1, Ordering::SeqCst)
        ))
    }

    fn focused(cx: &mut VisualTestContext) -> String {
        focus_of(&a11y(cx), "gpui_focus")
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    #[gpui::test]
    fn the_settings_panel_keeps_the_keyboard_until_escape(cx: &mut TestAppContext) {
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.log_dir = Some(temp_dir("log"));
        let (view, cx) = open("alpha", backend, cx);
        cx.update(|window, _| window.activate_window());
        settle(cx);
        assert!(cx.debug_bounds("settings").is_none());
        view.update_in(cx, |this, window, cx| {
            window.focus(&this.settings_button, cx)
        });
        let tree = a11y(cx);
        assert_eq!(
            spoken(&tree, r#"Name("settings-button")"#)["label"],
            "Settings"
        );
        press_enter(cx);
        view.read_with(cx, |this, _| assert!(this.settings_open));
        let tree = a11y(cx);
        let dialog = spoken(&tree, r#"Name("settings")"#);
        assert_eq!(dialog["role"], "Dialog");
        assert_eq!(dialog["label"], "Settings");
        // The keyboard starts on the theme in use.
        assert_eq!(
            focus_of(&tree, "gpui_focus"),
            r#"NamedInteger("settings-theme", 0)"#
        );
        let system = spoken(&tree, r#"NamedInteger("settings-theme", 0)"#);
        assert_eq!(system["role"], "RadioButton");
        assert_eq!(system["toggled"], "True");
        // Tab goes round the panel's controls and never leaves it: three
        // themes, five languages, the update check, the log and Close.
        let mut seen = Vec::new();
        for _ in 0..11 {
            cx.simulate_keystrokes("tab");
            cx.run_until_parked();
            seen.push(focused(cx));
        }
        assert_eq!(seen[9], r#"Name("settings-close")"#);
        assert_eq!(seen[10], r#"NamedInteger("settings-theme", 0)"#);
        assert!(
            seen.iter().all(|id| id.contains("settings")),
            "the keyboard left the panel: {seen:?}"
        );
        cx.simulate_keystrokes("shift-tab");
        cx.run_until_parked();
        assert_eq!(focused(cx), r#"Name("settings-close")"#);
        // Up and Down move in the panel, not through the results.
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        view.read_with(cx, |this, _| assert_eq!(this.selected, Some(0)));
        assert_eq!(focused(cx), r#"NamedInteger("settings-theme", 0)"#);
        // Esc closes it and gives the keyboard back to the Settings button.
        cx.simulate_keystrokes("escape");
        settle(cx);
        view.read_with(cx, |this, _| {
            assert!(!this.settings_open);
            // Esc only closed the panel.
            assert_eq!(this.selected, Some(0));
        });
        assert!(cx.debug_bounds("settings").is_none());
        assert_eq!(focused(cx), r#"Name("settings-button")"#);
        // The close button does the same.
        click("settings-button", cx);
        click("settings-close", cx);
        view.read_with(cx, |this, _| assert!(!this.settings_open));
    }

    #[gpui::test]
    fn the_theme_and_the_update_check_are_picked_in_settings_and_kept(cx: &mut TestAppContext) {
        let dir = temp_dir("settings");
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.theme_path = Some(dir.join("theme"));
        let updates_path = backend.updates_path.clone().unwrap();
        let (view, cx) = open("alpha", backend, cx);
        click("settings-button", cx);
        click("theme-light", cx);
        assert_eq!(theme::choice(), theme::Choice::Light);
        assert_eq!(theme::palette().bg, theme::LIGHT.bg);
        assert_eq!(
            theme::read_setting(&dir.join("theme")),
            Some(theme::Choice::Light)
        );
        let tree = a11y(cx);
        assert_eq!(
            spoken(&tree, r#"NamedInteger("settings-theme", 1)"#)["toggled"],
            "True"
        );
        click("theme-dark", cx);
        assert_eq!(theme::palette().bg, theme::DARK.bg);
        assert_eq!(
            theme::read_setting(&dir.join("theme")),
            Some(theme::Choice::Dark)
        );

        // The update check: on, then off and kept, then on again.
        let updates = spoken(&a11y(cx), r#"Name("settings-updates")"#);
        assert_eq!(updates["role"], "CheckBox");
        assert_eq!(updates["toggled"], "True");
        click("settings-updates", cx);
        view.read_with(cx, |this, _| assert!(!this.update_check_on));
        assert!(updates::UpdateState::load(&updates_path).disabled);
        assert_eq!(
            spoken(&a11y(cx), r#"Name("settings-updates")"#)["toggled"],
            "False"
        );
        click("settings-updates", cx);
        view.read_with(cx, |this, _| assert!(this.update_check_on));
        assert!(!updates::UpdateState::load(&updates_path).disabled);

        // The language, as in the sidebar's list.
        click("settings-language-fr", cx);
        assert_eq!(i18n::current(), i18n::Lang::Fr);
        i18n::set(i18n::Lang::En);
        theme::set_choice(theme::Choice::System);
        std::fs::remove_dir_all(dir).ok();
        std::fs::remove_file(updates_path).ok();
    }

    #[gpui::test]
    fn an_environment_variable_wins_and_the_panel_says_so(cx: &mut TestAppContext) {
        let dir = temp_dir("settings-env");
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.theme_path = Some(dir.join("theme"));
        let (view, cx) = open("alpha", backend, cx);
        view.update(cx, |this, _| {
            this.overrides = Overrides {
                theme: Some(theme::Choice::Dark),
                language: Some(i18n::Lang::Fr),
                updates_off: true,
            };
        });
        click("settings-button", cx);
        let tree = a11y(cx);
        assert_eq!(
            spoken(&tree, r#"Name("settings-theme-note")"#)["label"],
            "Set by RADAR_THEME=dark, which wins over this setting."
        );
        assert_eq!(
            spoken(&tree, r#"Name("settings-updates-note")"#)["label"],
            "Set by RADAR_UPDATE_CHECK=off, which wins over this setting."
        );
        assert!(
            spoken(&tree, r#"Name("settings-language-note")"#)["label"]
                .as_str()
                .unwrap()
                .contains("Français")
        );
        // The theme the variable names is shown, and the others can't be
        // picked or reached with the keyboard.
        assert_eq!(
            spoken(&tree, r#"NamedInteger("settings-theme", 2)"#)["toggled"],
            "True"
        );
        assert_eq!(
            spoken(&tree, r#"Name("settings-updates")"#)["toggled"],
            "False"
        );
        assert_eq!(focus_of(&tree, "gpui_focus"), a11y_settings_language_id(0));
        click("theme-light", cx);
        click("settings-updates", cx);
        assert_eq!(theme::choice(), theme::Choice::System);
        assert!(!dir.join("theme").exists());
        view.read_with(cx, |this, _| assert!(this.settings_open));
        std::fs::remove_dir_all(dir).ok();
    }

    fn a11y_settings_language_id(ix: usize) -> String {
        let lang = i18n::Lang::ALL[ix] as usize;
        format!(r#"NamedInteger("settings-language", {lang})"#)
    }

    #[gpui::test]
    fn open_log_folder_opens_the_folder_of_the_log(cx: &mut TestAppContext) {
        let dir = temp_dir("log");
        let mut backend = backend(&Arc::new(AtomicBool::new(true)));
        backend.log_dir = Some(dir.clone());
        let (_view, cx) = open("", backend, cx);
        click("settings-button", cx);
        assert_eq!(
            spoken(&a11y(cx), r#"Name("settings-log")"#)["label"],
            "Open log folder"
        );
        click("settings-log", cx);
        // The test platform records the folder; nothing opens.
        assert_eq!(cx.opened_path(), Some(dir.clone()));
        assert!(dir.is_dir());
        std::fs::remove_dir_all(dir).ok();
    }

    /// How the README writes a key bound as `keystroke`, such as `Ctrl K`
    /// for `ctrl-k` (and for `cmd-k`, which the README names beside it).
    fn readme_keys(keystroke: &gpui::KeybindingKeystroke) -> String {
        let modifiers = keystroke.modifiers();
        let mut parts = Vec::new();
        if modifiers.control || modifiers.platform {
            parts.push("Ctrl".to_string());
        }
        if modifiers.alt {
            parts.push("Alt".to_string());
        }
        if modifiers.shift {
            parts.push("Shift".to_string());
        }
        let key = keystroke.key();
        parts.push(match key {
            "pagedown" => "Page Down".to_string(),
            "pageup" => "Page Up".to_string(),
            "escape" => "Esc".to_string(),
            key if key.chars().count() == 1 => key.to_uppercase(),
            key => {
                let mut chars = key.chars();
                let first = chars.next().unwrap().to_uppercase();
                format!("{first}{}", chars.as_str())
            }
        });
        parts.join(" ")
    }

    #[gpui::test]
    fn every_bound_key_is_in_the_settings_and_the_readme(cx: &mut TestAppContext) {
        let bound: Vec<String> = cx.update(|cx| {
            bind_keys(cx);
            crate::selectable_text::bind_keys(cx);
            cx.key_bindings()
                .borrow()
                .bindings()
                .flat_map(|binding| binding.keystrokes().iter().map(readme_keys))
                .collect()
        });
        assert!(bound.len() >= 16, "{bound:?}");
        let listed: Vec<&str> = shortcuts()
            .iter()
            .flat_map(|(keys, _)| keys.split(" / "))
            .collect();
        let readme = include_str!("../README.md");
        let table = readme
            .split("## Keyboard")
            .nth(1)
            .and_then(|rest| rest.split("\n## ").next())
            .expect("the README has a Keyboard section");
        for keys in &bound {
            assert!(
                listed.contains(&keys.as_str()),
                "{keys} is not in the settings' list"
            );
        }
        for keys in &listed {
            assert!(
                table.contains(&format!("`{keys}`")),
                "{keys} is not in the README's Keyboard table"
            );
        }
    }

    // --- Tooltips ---

    /// Rests the pointer on `name` long enough for its tooltip.
    fn hover(name: &'static str, cx: &mut VisualTestContext) {
        let bounds = cx
            .debug_bounds(name)
            .unwrap_or_else(|| panic!("{name} is not on screen"));
        cx.simulate_mouse_move(bounds.center(), None, Modifiers::default());
        cx.executor().advance_clock(Duration::from_millis(600));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn icon_buttons_and_cut_off_text_show_their_full_text(cx: &mut TestAppContext) {
        let (_view, cx) = open("alpha", backend(&Arc::new(AtomicBool::new(true))), cx);
        assert!(cx.debug_bounds("tooltip Next result").is_none());
        hover("next", cx);
        assert!(cx.debug_bounds("tooltip Next result").is_some());
        hover("search-clear", cx);
        assert!(cx.debug_bounds("tooltip Clear search").is_some());
        hover("settings-button", cx);
        assert!(cx.debug_bounds("tooltip Settings").is_some());
        hover("row-1", cx);
        assert!(cx.debug_bounds("tooltip beta").is_some());
        hover("copy-line-rid", cx);
        assert!(cx.debug_bounds("tooltip Repository: rad:zalpha").is_some());
    }
}
