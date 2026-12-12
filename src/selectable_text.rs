// Read-only text that can be selected with the mouse and copied, with
// clickable links.

use crate::i18n::t;
use std::ops::Range;

use gpui::{
    App, ClipboardItem, Context, CursorStyle, FocusHandle, Focusable, HighlightStyle, Hsla,
    KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    PromptLevel, SharedString, StyledText, Subscription, TextLayout, UnderlineStyle, Window,
    actions, anchored, canvas, deferred, div, point, prelude::*, px,
};

use crate::theme;

actions!(selectable_text, [CopySelection, SelectAllText]);

/// Registers the copy and select-all keys. Call once at startup.
pub fn bind_keys(cx: &mut App) {
    let context = Some("SelectableText");
    cx.bind_keys([
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-c"
            } else {
                "ctrl-c"
            },
            CopySelection,
            context,
        ),
        KeyBinding::new(
            if cfg!(target_os = "macos") {
                "cmd-a"
            } else {
                "ctrl-a"
            },
            SelectAllText,
            context,
        ),
    ]);
}

/// A link found in the text.
#[derive(Clone, Debug, PartialEq)]
pub struct Link {
    pub range: Range<usize>,
    pub url: String,
}

pub struct SelectableText {
    /// Names the block for the UI tests.
    name: &'static str,
    /// How screen readers present the text, with a heading's level.
    role: gpui::Role,
    level: Option<usize>,
    focus_handle: FocusHandle,
    text: SharedString,
    links: Vec<Link>,
    /// Styled runs, such as bold or inline code.
    styles: Vec<(Range<usize>, HighlightStyle)>,
    /// Where styles and links start and stop, worked out once per text.
    runs: Vec<Run>,
    /// Where the drag started and where it is now, as byte offsets.
    anchor: usize,
    head: usize,
    dragging: bool,
    /// Set by a double or triple click, so releasing the button doesn't
    /// follow a link.
    multi_click: bool,
    /// The link under the pointer and where the pointer is, so its address
    /// can be shown beside it.
    hovered: Option<(usize, Point<Pixels>)>,
    layout: Option<TextLayout>,
    _blur: Subscription,
}

impl SelectableText {
    /// Presents the text to screen readers as a heading of `level`.
    pub fn set_heading(&mut self, level: usize) {
        self.role = gpui::Role::Heading;
        self.level = Some(level);
    }

    /// Presents the text to screen readers as code.
    pub fn set_code(&mut self) {
        self.role = gpui::Role::Code;
    }

    pub fn new(name: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        // Only one block shows a selection at a time.
        let blur = cx.on_blur(&focus_handle, window, |this, _, cx| {
            this.head = this.anchor;
            cx.notify();
        });
        Self {
            name,
            role: gpui::Role::Label,
            level: None,
            focus_handle,
            text: "".into(),
            links: Vec::new(),
            styles: Vec::new(),
            runs: Vec::new(),
            anchor: 0,
            head: 0,
            dragging: false,
            multi_click: false,
            hovered: None,
            layout: None,
            _blur: blur,
        }
    }

    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        if text == self.text {
            return;
        }
        self.links = find_links(&text);
        self.styles.clear();
        self.runs = runs(&self.styles, &self.links);
        self.text = text;
        self.anchor = 0;
        self.head = 0;
        self.dragging = false;
        self.hovered = None;
        self.layout = None;
        cx.notify();
    }

    /// Sets text whose styled runs and links are already known.
    pub fn set_rich(
        &mut self,
        text: impl Into<SharedString>,
        styles: Vec<(Range<usize>, HighlightStyle)>,
        links: Vec<Link>,
        cx: &mut Context<Self>,
    ) {
        let mut links = links;
        links.sort_by_key(|link| link.range.start);
        let mut styles = styles;
        styles.sort_by_key(|(range, _)| range.start);
        self.text = text.into();
        self.runs = runs(&styles, &links);
        self.styles = styles;
        self.links = links;
        self.anchor = 0;
        self.head = 0;
        self.dragging = false;
        self.hovered = None;
        self.layout = None;
        cx.notify();
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    /// The address of the link under the pointer, if any.
    pub fn hovered_url(&self) -> Option<&str> {
        let (ix, _) = self.hovered?;
        Some(self.links.get(ix)?.url.as_str())
    }

    /// The link drawn under a point. A point beside the text is on no link.
    fn link_at(&self, position: Point<Pixels>) -> Option<usize> {
        let index = self.layout.as_ref()?.index_for_position(position).ok()?;
        self.links
            .iter()
            .position(|link| link.range.contains(&index))
    }

    /// Opens a link. When its text is an address on another site than the
    /// one it opens, asks first and shows where it goes.
    fn open_link(&self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.links.get(ix) else {
            return;
        };
        // Only an address that parses opens, and in its normal form.
        let Some(url) = normalised_link(&link.url) else {
            return;
        };
        let shown = &self.text[link.range.clone()];
        let Some(warning) = disguised_link(shown, &url) else {
            cx.open_url(&url);
            return;
        };
        let answer = window.prompt(
            PromptLevel::Warning,
            &warning,
            Some(&t!("link.confirm", shown = shown, url = url)),
            &[t!("action.open").as_str(), t!("action.cancel").as_str()],
            cx,
        );
        cx.spawn(async move |_, cx| {
            if answer.await == Ok(0) {
                cx.update(|cx| cx.open_url(&url));
            }
        })
        .detach();
    }

    fn index_at(&self, position: Point<Pixels>) -> usize {
        let Some(layout) = &self.layout else {
            return 0;
        };
        let index = match layout.index_for_position(position) {
            Ok(index) | Err(index) => index,
        };
        floor_char_boundary(&self.text, index)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        let index = self.index_at(event.position);
        self.multi_click = event.click_count > 1;
        match event.click_count {
            2 => {
                let word = word_at(&self.text, index);
                self.anchor = word.start;
                self.head = word.end;
            }
            count if count >= 3 => {
                self.anchor = 0;
                self.head = self.text.len();
            }
            _ if event.modifiers.shift => self.head = index,
            _ => {
                self.anchor = index;
                self.head = index;
                self.dragging = true;
            }
        }
        cx.notify();
    }

    /// Follows the pointer while selecting, also outside the block.
    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let index = self.index_at(position);
        if index != self.head {
            self.head = index;
            cx.notify();
        }
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dragging {
            return;
        }
        let hovered = self.link_at(event.position).map(|ix| (ix, event.position));
        if hovered.map(|(ix, _)| ix) != self.hovered.map(|(ix, _)| ix) {
            self.hovered = hovered;
            cx.notify();
        }
    }

    fn on_hover(&mut self, hovered: &bool, _: &mut Window, cx: &mut Context<Self>) {
        if !hovered && self.hovered.take().is_some() {
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let was_dragging = std::mem::take(&mut self.dragging);
        // A plain click on a link, with nothing selected, opens it. Only a
        // release on the link's own text counts, not one beside it.
        if was_dragging
            && !self.multi_click
            && self.anchor == self.head
            && let Some(ix) = self.link_at(event.position)
        {
            self.open_link(ix, window, cx);
        }
    }

    /// The button went up outside the block: the drag ends, nothing opens.
    fn on_mouse_up_out(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.dragging) {
            cx.notify();
        }
    }

    fn copy(&mut self, _: &CopySelection, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selection().is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(self.selected_text().to_string()));
        }
    }

    fn select_all(&mut self, _: &SelectAllText, _: &mut Window, cx: &mut Context<Self>) {
        self.anchor = 0;
        self.head = self.text.len();
        cx.notify();
    }

    /// Non-overlapping styled ranges for the styles, links and selection,
    /// in one pass over the runs worked out when the text was set.
    fn highlights(&self) -> Vec<(Range<usize>, HighlightStyle)> {
        let accent: Hsla = theme::accent();
        with_selection(&self.runs, self.selection())
            .into_iter()
            .map(|run| {
                let mut style = run
                    .style
                    .map_or_else(HighlightStyle::default, |ix| self.styles[ix].1);
                if run.link {
                    style.color = Some(accent);
                    style.underline = Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(accent.opacity(0.6)),
                        wavy: false,
                    });
                }
                if run.selected {
                    style.background_color = Some(theme::selection());
                }
                (run.range, style)
            })
            .collect()
    }
}

impl Focusable for SelectableText {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SelectableText {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let styled = StyledText::new(self.text.clone()).with_highlights(self.highlights());
        self.layout = Some(styled.layout().clone());
        let name = self.name;
        // The address of the link under the pointer, shown below it, so a
        // link's text can't hide where it goes.
        let target = self.hovered.and_then(|(_, position)| {
            let url = self.hovered_url()?.to_string();
            Some(deferred(
                anchored()
                    .position(position + point(px(0.), px(20.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .debug_selector(|| "link-target".to_string())
                            .max_w(px(560.))
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::surface())
                            .text_color(theme::text_dim())
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .font_weight(gpui::FontWeight::NORMAL)
                            .child(url),
                    ),
            ))
        });
        // While selecting, follow the pointer anywhere in the window, so the
        // selection doesn't stop at the block's edge.
        let follow = self.dragging.then(|| {
            let this = cx.entity().downgrade();
            canvas(
                |_, _, _| {},
                move |_, _, window, _| {
                    window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| {
                        this.update(cx, |this, cx| {
                            if this.dragging {
                                this.drag_to(event.position, cx);
                            }
                        })
                        .ok();
                    });
                },
            )
            .absolute()
            .size_0()
        });
        div()
            .id(name)
            .role(self.role)
            .aria_label(self.text.clone())
            // Windows reads plain text and code from the value.
            .when(self.role != gpui::Role::Heading, |el| {
                el.aria_value(self.text.clone())
            })
            .when_some(self.level, |el, level| el.aria_level(level))
            .key_context("SelectableText")
            .debug_selector(|| name.to_string())
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::select_all))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up_out))
            .on_hover(cx.listener(Self::on_hover))
            .child(styled)
            .children(follow)
            .children(target)
    }
}

/// A stretch of text with one look: which styled run it is in, if any,
/// whether it is a link, and whether it is selected.
#[derive(Clone, Debug, PartialEq)]
struct Run {
    range: Range<usize>,
    style: Option<usize>,
    link: bool,
    selected: bool,
}

/// Splits the text where styles and links start and stop. Both lists are
/// sorted and don't overlap within themselves, so one pass over each will
/// do. Plain stretches are left out.
fn runs(styles: &[(Range<usize>, HighlightStyle)], links: &[Link]) -> Vec<Run> {
    let mut edges: Vec<usize> = styles
        .iter()
        .map(|(range, _)| range)
        .chain(links.iter().map(|link| &link.range))
        .flat_map(|range| [range.start, range.end])
        .collect();
    edges.sort_unstable();
    edges.dedup();
    let (mut style, mut link) = (0, 0);
    let mut out = Vec::new();
    for pair in edges.windows(2) {
        let range = pair[0]..pair[1];
        while style < styles.len() && styles[style].0.end <= range.start {
            style += 1;
        }
        while link < links.len() && links[link].range.end <= range.start {
            link += 1;
        }
        let in_style = styles
            .get(style)
            .is_some_and(|(styled, _)| styled.start <= range.start);
        let in_link = links
            .get(link)
            .is_some_and(|link| link.range.start <= range.start);
        if in_style || in_link {
            out.push(Run {
                range,
                style: in_style.then_some(style),
                link: in_link,
                selected: false,
            });
        }
    }
    out
}

/// The runs with the selection laid over them: runs split at its edges, and
/// the plain text inside it added as runs of its own.
fn with_selection(runs: &[Run], selection: Range<usize>) -> Vec<Run> {
    if selection.is_empty() {
        return runs.to_vec();
    }
    let plain = |range: Range<usize>| Run {
        range,
        style: None,
        link: false,
        selected: true,
    };
    let mut out = Vec::with_capacity(runs.len() + 3);
    // Where the selected text not yet covered starts.
    let mut cursor = selection.start;
    for run in runs {
        let gap = cursor..run.range.start.min(selection.end);
        if !gap.is_empty() {
            out.push(plain(gap));
        }
        let cuts = [
            run.range.start,
            selection.start.clamp(run.range.start, run.range.end),
            selection.end.clamp(run.range.start, run.range.end),
            run.range.end,
        ];
        for pair in cuts.windows(2) {
            if pair[0] < pair[1] {
                out.push(Run {
                    range: pair[0]..pair[1],
                    selected: selection.start <= pair[0] && pair[1] <= selection.end,
                    ..run.clone()
                });
            }
        }
        cursor = cursor.max(run.range.end);
    }
    if cursor < selection.end {
        out.push(plain(cursor..selection.end));
    }
    out
}

/// The site an address points at: lower case, without `www.`, a port or a
/// user name, and in the form the address resolves to (`ExAmple.org.` is
/// `example.org`, a name in another script is its `xn--` form).
fn host_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed
        .host_str()?
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host).to_string();
    (!host.is_empty()).then_some(host)
}

/// A link's text that reads as a site, though it is not an address Radar
/// would turn into a link by itself: `github.com`, `GitHub.com/x`, or a name
/// written in letters of another script, such as a Cyrillic `і` in `gіthub`.
fn as_site(text: &str) -> Option<String> {
    if text.contains(['@', ' ']) || text.contains("://") {
        return None;
    }
    let host = text.split(['/', '?', '#', ':']).next()?;
    let labels: Vec<&str> = host.split('.').collect();
    let valid = labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty() && label.chars().all(|c| c.is_alphanumeric() || c == '-')
        })
        && labels
            .last()
            .is_some_and(|tld| KNOWN_TLDS.contains(&tld.to_lowercase().as_str()));
    valid.then(|| format!("https://{text}"))
}

/// A warning when a link's text is itself an address or a site name, on
/// another site than the link opens: `[github.com](https://evil.example)`.
fn disguised_link(shown: &str, url: &str) -> Option<String> {
    let shown = trim_end(shown.trim());
    let shown_host = host_of(&as_url(shown).or_else(|| as_site(shown))?)?;
    let real_host = host_of(url)?;
    (shown_host != real_host).then(|| t!("link.disguised", real = real_host, shown = shown_host))
}

/// The address a link opens, parsed and written out in its normal form:
/// `HTTPS://Example.org` becomes `https://example.org/`. Only web and mail
/// addresses open; anything else, or an address that doesn't parse, gives
/// `None`.
pub fn normalised_link(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url.trim()).ok()?;
    let opens = match parsed.scheme() {
        "http" | "https" => parsed.host_str().is_some_and(|host| !host.is_empty()),
        "mailto" => !parsed.path().is_empty(),
        _ => false,
    };
    opens.then(|| parsed.into())
}

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

/// The word around a byte offset. Punctuation and spaces select themselves.
fn word_at(text: &str, index: usize) -> Range<usize> {
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let index = floor_char_boundary(text, index);
    let Some(under) = text[index..]
        .chars()
        .next()
        .or_else(|| text[..index].chars().last())
    else {
        return 0..0;
    };
    if !is_word(under) {
        let end = (index + under.len_utf8()).min(text.len());
        return index.min(end)..end;
    }
    let start = text[..index]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word(*c))
        .last()
        .map_or(index, |(ix, _)| ix);
    let end = text[index..]
        .char_indices()
        .find(|(_, c)| !is_word(*c))
        .map_or(text.len(), |(ix, _)| index + ix);
    start..end
}

/// Finds web addresses: anything starting with `http://` or `https://`, and
/// bare addresses such as `github.com/owner/repo` or `www.example.org`.
pub fn find_links(text: &str) -> Vec<Link> {
    let mut links = Vec::new();
    let mut offset = 0;
    for piece in text.split_inclusive(char::is_whitespace) {
        let token = piece.trim_end();
        let start_trim = token.len() - token.trim_start_matches(['(', '<', '[', '"', '\'']).len();
        let core = trim_end(&token[start_trim..]);
        if let Some(url) = as_url(core).and_then(|url| normalised_link(&url)) {
            let start = offset + start_trim;
            links.push(Link {
                range: start..start + core.len(),
                url,
            });
        }
        offset += piece.len();
    }
    links
}

/// Drops punctuation after an address. A closing bracket stays when the
/// address opened it, as in `wiki/Rust_(programming_language)`.
fn trim_end(token: &str) -> &str {
    let mut core = token;
    while let Some(last) = core.chars().last() {
        let unbalanced = |open: char| core.matches(open).count() < core.matches(last).count();
        let drop = match last {
            '.' | ',' | ';' | ':' | '!' | '?' | '>' | '"' | '\'' => true,
            ')' => unbalanced('('),
            ']' => unbalanced('['),
            _ => false,
        };
        if !drop {
            break;
        }
        core = &core[..core.len() - last.len_utf8()];
    }
    core
}

/// Endings that make a bare `name.ending/path` an address. Others, such as
/// `.toml`, `.rs` or `.md`, are far more often file names.
const KNOWN_TLDS: &[&str] = &[
    "com", "org", "net", "io", "dev", "app", "xyz", "edu", "gov", "info", "co", "me", "ai", "eu",
    "uk", "de", "fr", "nl", "ch", "se", "fi", "jp", "ca", "au", "us", "tech", "page", "site",
    "network", "social", "zone",
];

fn as_url(token: &str) -> Option<String> {
    let lower = token.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        // Something must follow the scheme.
        return (token.split("://").nth(1)?.len() > 2).then(|| token.to_string());
    }
    if token.contains('@') || token.contains("://") {
        return None;
    }
    let host = token.split('/').next()?;
    let has_path = token.len() > host.len() + 1;
    let labels: Vec<&str> = host.split('.').collect();
    let valid_host = labels.len() >= 2
        && labels.iter().all(|label| {
            !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        })
        && labels
            .last()
            .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()));
    // A bare word with a dot ("v1.2", "main.rs") is not a link, nor is a
    // path of file names ("Cargo.toml/Cargo.lock"): require a www prefix, or
    // a path after a well-known ending.
    let known_tld = labels
        .last()
        .is_some_and(|tld| KNOWN_TLDS.contains(&tld.to_ascii_lowercase().as_str()));
    (valid_host && (lower.starts_with("www.") || (has_path && known_tld)))
        .then(|| format!("https://{token}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(text: &str) -> Vec<String> {
        find_links(text).into_iter().map(|link| link.url).collect()
    }

    #[test]
    fn finds_links_with_and_without_a_scheme() {
        assert_eq!(
            urls("Mirror of github.com/panedivitasei/AvatarEditorRecomp"),
            vec!["https://github.com/panedivitasei/AvatarEditorRecomp"]
        );
        assert_eq!(
            urls("Home: https://interplane.io. See (http://a.example/x)!"),
            vec!["https://interplane.io/", "http://a.example/x"]
        );
        assert_eq!(
            urls("visit www.example.org today"),
            vec!["https://www.example.org/"]
        );
    }

    #[test]
    fn ignores_things_that_only_look_like_links() {
        assert!(urls("edit main.rs for v1.2 or mail me@example.com").is_empty());
        assert!(urls("a/b and and/or").is_empty());
        assert!(urls("https://").is_empty());
    }

    #[test]
    fn link_ranges_point_at_the_link_text() {
        let text = "é see <github.com/a/b>, ok";
        let links = find_links(text);
        assert_eq!(&text[links[0].range.clone()], "github.com/a/b");
    }

    #[test]
    fn a_link_whose_text_names_another_site_is_flagged() {
        assert_eq!(
            disguised_link(
                "https://github.com/radicle-dev/heartwood",
                "https://evil.example/login"
            )
            .as_deref(),
            Some("This link opens evil.example, not github.com")
        );
        // The same site, written another way, is fine.
        assert_eq!(
            disguised_link("github.com/a/b", "HTTPS://www.GitHub.com:443/a/b"),
            None
        );
        // Words that are not an address are fine too.
        assert_eq!(disguised_link("the docs", "https://evil.example"), None);
        assert_eq!(disguised_link("Cargo.toml", "https://evil.example"), None);
    }

    #[test]
    fn a_link_whose_text_is_a_bare_site_name_is_flagged() {
        assert_eq!(
            disguised_link("github.com", "https://evil.example/login").as_deref(),
            Some("This link opens evil.example, not github.com")
        );
        assert_eq!(
            disguised_link(" GitHub.com/radicle ", "https://evil.example").as_deref(),
            Some("This link opens evil.example, not github.com")
        );
        // The same site is fine, whatever its case or a trailing dot.
        assert_eq!(disguised_link("github.com", "https://GITHUB.com./x"), None);
        assert_eq!(
            disguised_link("www.github.com.", "https://github.com"),
            None
        );
        // A look-alike letter from another script is another site.
        assert_eq!(
            disguised_link("g\u{0456}thub.com", "https://github.com").as_deref(),
            Some("This link opens github.com, not xn--gthub-n2e.com")
        );
    }

    #[test]
    fn only_addresses_that_parse_are_opened_in_their_normal_form() {
        assert_eq!(
            normalised_link(" HTTPS://Example.ORG:443/a/./b ").as_deref(),
            Some("https://example.org/a/b")
        );
        assert_eq!(
            normalised_link("mailto:me@example.org").as_deref(),
            Some("mailto:me@example.org")
        );
        for bad in [
            "https://",
            "https://exa mple.org",
            "http://[::1",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "mailto:",
            "docs/guide.md",
            "https://evil\u{202E}.example",
        ] {
            assert_eq!(normalised_link(bad), None, "{bad}");
        }
        // A user name before the host does not hide the real host.
        assert_eq!(
            host_of("https://github.com@evil.example/x").as_deref(),
            Some("evil.example")
        );
    }

    #[test]
    fn word_at_selects_the_word_under_the_cursor() {
        let text = "hello wörld_1, ok";
        assert_eq!(&text[word_at(text, 1)], "hello");
        assert_eq!(&text[word_at(text, 8)], "wörld_1");
        assert_eq!(&text[word_at(text, 5)], " ");
        assert_eq!(word_at("", 0), 0..0);
    }

    fn link(range: Range<usize>) -> Link {
        Link {
            range,
            url: String::new(),
        }
    }

    fn style(range: Range<usize>) -> (Range<usize>, HighlightStyle) {
        (range, HighlightStyle::default())
    }

    /// `(range, is_link, is_selected, is_styled)` for each run.
    fn flags(runs: &[Run]) -> Vec<(Range<usize>, bool, bool, bool)> {
        runs.iter()
            .map(|run| {
                (
                    run.range.clone(),
                    run.link,
                    run.selected,
                    run.style.is_some(),
                )
            })
            .collect()
    }

    /// The old way: every edge pair against every range.
    fn reference(
        styles: &[Range<usize>],
        links: &[Range<usize>],
        selection: Range<usize>,
    ) -> Vec<(Range<usize>, bool, bool, bool)> {
        let mut edges: Vec<usize> = styles
            .iter()
            .chain(links)
            .flat_map(|range| [range.start, range.end])
            .collect();
        if !selection.is_empty() {
            edges.extend([selection.start, selection.end]);
        }
        edges.sort_unstable();
        edges.dedup();
        let inside = |outer: &Range<usize>, inner: &Range<usize>| {
            outer.start <= inner.start && inner.end <= outer.end
        };
        edges
            .windows(2)
            .map(|pair| pair[0]..pair[1])
            .map(|range| {
                (
                    range.clone(),
                    links.iter().any(|link| inside(link, &range)),
                    !selection.is_empty() && inside(&selection, &range),
                    styles.iter().any(|styled| inside(styled, &range)),
                )
            })
            .filter(|(_, link, selected, styled)| *link || *selected || *styled)
            .collect()
    }

    #[test]
    fn runs_split_where_styles_links_and_selection_meet() {
        let links = vec![link(4..10)];
        let base = runs(&[], &links);
        assert_eq!(
            flags(&with_selection(&base, 0..6)),
            vec![
                (0..4, false, true, false),
                (4..6, true, true, false),
                (6..10, true, false, false)
            ]
        );
        assert_eq!(
            flags(&with_selection(&base, 3..3)),
            vec![(4..10, true, false, false)]
        );
        // A styled run splits the link and adds its own range.
        let styled = runs(&[style(0..6)], &links);
        assert_eq!(
            flags(&styled),
            vec![
                (0..4, false, false, true),
                (4..6, true, false, true),
                (6..10, true, false, false)
            ]
        );
    }

    #[test]
    fn runs_match_the_old_quadratic_split() {
        let styles = [0..3, 5..9, 12..20, 20..22, 30..31];
        let links = [2..6, 9..14, 21..25, 40..48];
        let styled: Vec<_> = styles.iter().cloned().map(style).collect();
        let linked: Vec<_> = links.iter().cloned().map(link).collect();
        let base = runs(&styled, &linked);
        for start in 0..50 {
            for end in start..50 {
                assert_eq!(
                    flags(&with_selection(&base, start..end)),
                    reference(&styles, &links, start..end),
                    "selection {start}..{end}"
                );
            }
        }
    }

    #[test]
    fn many_styled_runs_are_split_quickly() {
        // A long README paragraph full of inline code and links. The old
        // split took about 4·S² steps: many seconds here.
        let styles: Vec<_> = (0..20_000).map(|i| style(i * 10..i * 10 + 4)).collect();
        let links: Vec<_> = (0..20_000).map(|i| link(i * 10 + 2..i * 10 + 6)).collect();
        let start = std::time::Instant::now();
        let base = runs(&styles, &links);
        let selected = with_selection(&base, 1_000..150_000);
        let elapsed = start.elapsed();
        assert_eq!(base.len(), 60_000);
        assert!(selected.len() > base.len());
        assert!(elapsed.as_millis() < 500, "{elapsed:?}");
    }

    #[test]
    fn file_paths_are_not_addresses_and_brackets_are_kept_when_balanced() {
        assert!(urls("see Cargo.toml/Cargo.lock and main.rs/lib.rs or docs.md/x").is_empty());
        assert_eq!(
            urls("https://en.wikipedia.org/wiki/Rust_(programming_language)"),
            vec!["https://en.wikipedia.org/wiki/Rust_(programming_language)"]
        );
        assert_eq!(
            urls("(see https://en.wikipedia.org/wiki/Rust_(lang)), then"),
            vec!["https://en.wikipedia.org/wiki/Rust_(lang)"]
        );
        assert_eq!(urls("[https://a.example/x]"), vec!["https://a.example/x"]);
        assert_eq!(
            urls("radicle.xyz/guides and app.radicle.network/nodes"),
            vec![
                "https://radicle.xyz/guides",
                "https://app.radicle.network/nodes"
            ]
        );
    }
}

#[cfg(test)]
mod ui_tests {
    use super::*;
    use gpui::{Entity, Modifiers, TestAppContext, VisualTestContext};

    fn open<'a>(
        text: &'static str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<SelectableText>, &'a mut VisualTestContext) {
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut view = SelectableText::new("block", window, cx);
            view.set_text(text, cx);
            view
        });
        cx.run_until_parked();
        (view, cx)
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
    fn clicking_a_link_opens_it(cx: &mut TestAppContext) {
        let (_, cx) = open("https://example.org/a/long/enough/path/to/hit", cx);
        let bounds = cx.debug_bounds("block").unwrap();
        cx.simulate_click(
            gpui::point(bounds.left() + px(40.), bounds.top() + px(5.)),
            Modifiers::default(),
        );
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://example.org/a/long/enough/path/to/hit")
        );
    }

    fn open_rich<'a>(
        text: &'static str,
        url: &'static str,
        cx: &'a mut TestAppContext,
    ) -> (Entity<SelectableText>, &'a mut VisualTestContext) {
        cx.update(bind_keys);
        let (view, cx) = cx.add_window_view(|window, cx| {
            let mut view = SelectableText::new("block", window, cx);
            let links = vec![Link {
                range: 0..text.len(),
                url: url.to_string(),
            }];
            view.set_rich(text, Vec::new(), links, cx);
            view
        });
        cx.run_until_parked();
        (view, cx)
    }

    #[gpui::test]
    fn a_link_that_does_not_parse_does_not_open(cx: &mut TestAppContext) {
        let (_, cx) = open_rich("broken", "https://exa mple.org", cx);
        let bounds = cx.debug_bounds("block").unwrap();
        cx.simulate_click(
            gpui::point(bounds.left() + px(10.), bounds.top() + px(5.)),
            Modifiers::default(),
        );
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);
        assert!(!cx.has_pending_prompt());
    }

    #[gpui::test]
    fn a_link_opens_in_its_normal_form(cx: &mut TestAppContext) {
        let (_, cx) = open_rich("the site", "HTTPS://Example.org", cx);
        let bounds = cx.debug_bounds("block").unwrap();
        cx.simulate_click(
            gpui::point(bounds.left() + px(10.), bounds.top() + px(5.)),
            Modifiers::default(),
        );
        cx.run_until_parked();
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.org/"));
    }

    #[gpui::test]
    fn a_link_named_after_another_site_asks_before_opening(cx: &mut TestAppContext) {
        let (_, cx) = open_rich("github.com", "https://evil.example/login", cx);
        let bounds = cx.debug_bounds("block").unwrap();
        cx.simulate_click(
            gpui::point(bounds.left() + px(10.), bounds.top() + px(5.)),
            Modifiers::default(),
        );
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);
    }

    #[gpui::test]
    fn a_disguised_link_asks_before_opening(cx: &mut TestAppContext) {
        let (_, cx) = open_rich(
            "https://github.com/radicle-dev/heartwood",
            "https://evil.example/login",
            cx,
        );
        let bounds = cx.debug_bounds("block").unwrap();
        let on_link = gpui::point(bounds.left() + px(40.), bounds.top() + px(5.));
        cx.simulate_click(on_link, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);

        cx.simulate_click(on_link, Modifiers::default());
        cx.run_until_parked();
        cx.simulate_prompt_answer("Open");
        cx.run_until_parked();
        assert_eq!(
            cx.opened_url().as_deref(),
            Some("https://evil.example/login")
        );
    }

    #[gpui::test]
    fn hovering_a_link_shows_where_it_goes(cx: &mut TestAppContext) {
        let (view, cx) = open_rich("the docs", "https://example.org/docs", cx);
        let bounds = cx.debug_bounds("block").unwrap();
        assert!(cx.debug_bounds("link-target").is_none());
        cx.simulate_mouse_move(
            gpui::point(bounds.left() + px(10.), bounds.top() + px(5.)),
            None,
            Modifiers::default(),
        );
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            assert_eq!(view.hovered_url(), Some("https://example.org/docs"))
        });
        let target = cx.debug_bounds("link-target").unwrap();
        assert!(target.top() > bounds.top());

        // Beside the text there is no link.
        cx.simulate_mouse_move(
            gpui::point(bounds.right() - px(2.), bounds.top() + px(5.)),
            None,
            Modifiers::default(),
        );
        cx.run_until_parked();
        view.read_with(cx, |view, _| assert_eq!(view.hovered_url(), None));
        assert!(cx.debug_bounds("link-target").is_none());
    }

    /// The block with space around it, so the pointer can leave it.
    struct Padded(Entity<SelectableText>);

    impl Render for Padded {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().p(px(100.)).child(self.0.clone())
        }
    }

    #[gpui::test]
    fn releasing_outside_the_block_opens_nothing(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|window, cx| {
            Padded(cx.new(|cx| {
                let mut view = SelectableText::new("block", window, cx);
                view.set_text("https://example.org/a/long/enough/path/to/hit", cx);
                view
            }))
        });
        cx.run_until_parked();
        let bounds = cx.debug_bounds("block").unwrap();
        let on_link = gpui::point(bounds.left() + px(40.), bounds.top() + px(5.));
        // Above the text, where the nearest character is the link's first.
        let above = gpui::point(bounds.left() + px(40.), bounds.top() - px(50.));
        cx.simulate_mouse_down(on_link, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(above, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_up(above, MouseButton::Left, Modifiers::default());
        cx.run_until_parked();
        assert_eq!(cx.opened_url(), None);
    }

    #[gpui::test]
    fn a_drag_selection_follows_the_pointer_past_the_edge(cx: &mut TestAppContext) {
        let (view, cx) = open("plain words here", cx);
        let bounds = cx.debug_bounds("block").unwrap();
        let y = bounds.top() + px(5.);
        cx.simulate_mouse_down(
            gpui::point(bounds.left(), y),
            MouseButton::Left,
            Modifiers::default(),
        );
        // Out of the block, below and to the right of its text.
        let outside = gpui::point(bounds.right() + px(10.), bounds.bottom() + px(60.));
        cx.simulate_mouse_move(outside, MouseButton::Left, Modifiers::default());
        view.read_with(cx, |view, _| {
            assert_eq!(view.selected_text(), "plain words here")
        });
        cx.simulate_mouse_up(outside, MouseButton::Left, Modifiers::default());
        view.read_with(cx, |view, _| {
            assert_eq!(view.selected_text(), "plain words here")
        });
    }

    #[gpui::test]
    fn select_all_then_copy_puts_the_text_on_the_clipboard(cx: &mut TestAppContext) {
        let (view, cx) = open("plain words here", cx);
        let bounds = cx.debug_bounds("block").unwrap();
        cx.simulate_click(
            gpui::point(bounds.left() + px(3.), bounds.top() + px(5.)),
            Modifiers::default(),
        );
        cx.simulate_keystrokes(&command("a"));
        cx.simulate_keystrokes(&command("c"));
        assert_eq!(
            cx.read_from_clipboard().and_then(|item| item.text()),
            Some("plain words here".to_string())
        );
        view.read_with(cx, |view, _| {
            assert_eq!(view.selected_text(), "plain words here")
        });
    }

    #[gpui::test]
    fn dragging_selects_part_and_double_click_selects_a_word(cx: &mut TestAppContext) {
        let (view, cx) = open("plain words here", cx);
        let bounds = cx.debug_bounds("block").unwrap();
        let y = bounds.top() + px(5.);
        cx.simulate_mouse_down(
            gpui::point(bounds.left(), y),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.simulate_mouse_move(
            gpui::point(bounds.left() + px(60.), y),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.simulate_mouse_up(
            gpui::point(bounds.left() + px(60.), y),
            MouseButton::Left,
            Modifiers::default(),
        );
        view.read_with(cx, |view, _| {
            let selected = view.selected_text();
            assert!(!selected.is_empty() && "plain words here".starts_with(selected));
            assert!(selected.len() < "plain words here".len());
        });

        cx.simulate_event(MouseDownEvent {
            button: MouseButton::Left,
            position: gpui::point(bounds.left() + px(3.), y),
            modifiers: Modifiers::default(),
            click_count: 2,
            first_mouse: false,
        });
        view.read_with(cx, |view, _| assert_eq!(view.selected_text(), "plain"));
    }
}
