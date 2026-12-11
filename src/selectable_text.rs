// Read-only text that can be selected with the mouse and copied, with
// clickable links.

use std::ops::Range;

use gpui::{
    App, ClipboardItem, Context, CursorStyle, FocusHandle, Focusable, HighlightStyle, Hsla,
    KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    SharedString, StyledText, Subscription, TextLayout, UnderlineStyle, Window, actions, div,
    prelude::*, px,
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
    focus_handle: FocusHandle,
    text: SharedString,
    links: Vec<Link>,
    /// Styled runs, such as bold or inline code.
    styles: Vec<(Range<usize>, HighlightStyle)>,
    /// Where the drag started and where it is now, as byte offsets.
    anchor: usize,
    head: usize,
    dragging: bool,
    /// Set by a double or triple click, so releasing the button doesn't
    /// follow a link.
    multi_click: bool,
    layout: Option<TextLayout>,
    _blur: Subscription,
}

impl SelectableText {
    pub fn new(name: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        // Only one block shows a selection at a time.
        let blur = cx.on_blur(&focus_handle, window, |this, _, cx| {
            this.head = this.anchor;
            cx.notify();
        });
        Self {
            name,
            focus_handle,
            text: "".into(),
            links: Vec::new(),
            styles: Vec::new(),
            anchor: 0,
            head: 0,
            dragging: false,
            multi_click: false,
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
        self.text = text;
        self.anchor = 0;
        self.head = 0;
        self.dragging = false;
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
        self.text = text.into();
        self.styles = styles;
        self.links = links;
        self.anchor = 0;
        self.head = 0;
        self.dragging = false;
        self.layout = None;
        cx.notify();
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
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

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dragging {
            let index = self.index_at(event.position);
            if index != self.head {
                self.head = index;
                cx.notify();
            }
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let was_dragging = std::mem::take(&mut self.dragging);
        // A plain click on a link, with nothing selected, opens it.
        if was_dragging && !self.multi_click && self.anchor == self.head {
            let index = self.index_at(event.position);
            if let Some(link) = self.links.iter().find(|link| link.range.contains(&index)) {
                cx.open_url(&link.url);
            }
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

    /// Non-overlapping styled ranges for the styles, links and selection.
    fn highlights(&self) -> Vec<(Range<usize>, HighlightStyle)> {
        let styled: Vec<Range<usize>> =
            self.styles.iter().map(|(range, _)| range.clone()).collect();
        highlight_ranges(&self.links, self.selection(), &styled)
            .into_iter()
            .map(|(range, is_link, is_selected)| {
                let accent: Hsla = theme::accent();
                let mut style = HighlightStyle::default();
                for (styled, extra) in &self.styles {
                    if styled.start <= range.start && range.end <= styled.end {
                        style.color = extra.color.or(style.color);
                        style.font_weight = extra.font_weight.or(style.font_weight);
                        style.font_style = extra.font_style.or(style.font_style);
                        style.background_color = extra.background_color.or(style.background_color);
                        style.strikethrough = extra.strikethrough.or(style.strikethrough);
                    }
                }
                if is_link {
                    style.color = Some(accent);
                    style.underline = Some(UnderlineStyle {
                        thickness: px(1.),
                        color: Some(accent.opacity(0.6)),
                        wavy: false,
                    });
                }
                if is_selected {
                    style.background_color = Some(theme::selection());
                }
                (range, style)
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
        div()
            .key_context("SelectableText")
            .debug_selector(|| name.to_string())
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::select_all))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(styled)
    }
}

/// Splits the text into ranges that are a link, selected, styled, or a mix.
/// Returns `(range, is_link, is_selected)`, in order, without plain ranges.
fn highlight_ranges(
    links: &[Link],
    selection: Range<usize>,
    styled: &[Range<usize>],
) -> Vec<(Range<usize>, bool, bool)> {
    let mut edges: Vec<usize> = links
        .iter()
        .map(|link| &link.range)
        .chain(styled)
        .flat_map(|range| [range.start, range.end])
        .collect();
    if !selection.is_empty() {
        edges.extend([selection.start, selection.end]);
    }
    edges.sort_unstable();
    edges.dedup();
    edges
        .windows(2)
        .filter_map(|pair| {
            let range = pair[0]..pair[1];
            let is_link = links
                .iter()
                .any(|link| link.range.start <= range.start && range.end <= link.range.end);
            let is_selected = selection.start <= range.start && range.end <= selection.end;
            let is_styled = styled
                .iter()
                .any(|styled| styled.start <= range.start && range.end <= styled.end);
            (is_link || is_selected || is_styled).then_some((range, is_link, is_selected))
        })
        .collect()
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
        let core = token[start_trim..]
            .trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '>', ']', '"', '\'']);
        if let Some(url) = as_url(core) {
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
    // A bare word with a dot ("v1.2", "main.rs") is not a link: require a
    // path or a www prefix.
    (valid_host && (has_path || lower.starts_with("www."))).then(|| format!("https://{token}"))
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
            vec!["https://interplane.io", "http://a.example/x"]
        );
        assert_eq!(
            urls("visit www.example.org today"),
            vec!["https://www.example.org"]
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
    fn word_at_selects_the_word_under_the_cursor() {
        let text = "hello wörld_1, ok";
        assert_eq!(&text[word_at(text, 1)], "hello");
        assert_eq!(&text[word_at(text, 8)], "wörld_1");
        assert_eq!(&text[word_at(text, 5)], " ");
        assert_eq!(word_at("", 0), 0..0);
    }

    #[test]
    fn highlight_ranges_split_where_link_and_selection_overlap() {
        let links = vec![Link {
            range: 4..10,
            url: String::new(),
        }];
        assert_eq!(
            highlight_ranges(&links, 0..6, &[]),
            vec![
                (0..4, false, true),
                (4..6, true, true),
                (6..10, true, false)
            ]
        );
        assert_eq!(
            highlight_ranges(&links, 3..3, &[]),
            vec![(4..10, true, false)]
        );
        // A styled run splits the link and adds its own range.
        assert_eq!(
            highlight_ranges(&links, 3..3, std::slice::from_ref(&(0..6))),
            vec![
                (0..4, false, false),
                (4..6, true, false),
                (6..10, true, false)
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
