// Markdown for the reading pane: READMEs and descriptions.
//
// `parse` turns Markdown into plain blocks. `build` gives every text block a
// `SelectableText`, so it can be selected, copied and its links clicked.
// `render` lays the blocks out.

use std::ops::Range;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, Entity, FontStyle, FontWeight,
    HighlightStyle, Pixels, Role, SharedString, StrikethroughStyle, Window, div, prelude::*, px,
    svg,
};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use crate::api::shown_text;
use crate::i18n::t;
use crate::selectable_text::{Link, SelectableText, find_links, normalised_link};
use crate::theme;

/// How a run of text inside a block is styled.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Inline {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
}

/// Text with its styled runs and links, as byte ranges into `text`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RichText {
    pub text: String,
    pub styles: Vec<(Range<usize>, Inline)>,
    pub links: Vec<Link>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading {
        level: u8,
        text: RichText,
    },
    Paragraph(RichText),
    Code(String),
    Quote(Vec<Block>),
    /// `start` is the first number of an ordered list.
    List {
        start: Option<u64>,
        items: Vec<Vec<Block>>,
    },
    Table {
        head: Vec<RichText>,
        rows: Vec<Vec<RichText>>,
    },
    Rule,
}

/// What to do with HTML tags inside the Markdown.
#[derive(Clone, Copy, PartialEq)]
pub enum RawHtml {
    /// Show the tags as written.
    AsText,
    /// Drop the tags and keep the words between them, as a web page would.
    Strip,
}

/// Reads Markdown written by others. Hidden characters, such as a
/// right-to-left override, are taken out of the text first. Relative links
/// stay text.
pub fn parse(source: &str, html: RawHtml) -> Vec<Block> {
    parse_in(source, html, None)
}

/// `parse`, with relative links and pictures (`docs/guide.md`, `../logo.png`)
/// opening the file they name in the repository `base` describes.
pub fn parse_in(source: &str, html: RawHtml, base: Option<&LinkBase>) -> Vec<Block> {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let source = shown_text(source);
    Reader {
        events: Parser::new_ext(&source, options),
        html,
        base,
        depth: 0,
    }
    .blocks()
}

/// Where the relative links of a document go: the web address of the
/// repository's files (ending in `/`), and the folder the document is in.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkBase {
    pub root: String,
    pub dir: Vec<String>,
}

/// Whether `link` starts with a scheme of its own, such as `javascript:`.
fn has_scheme(link: &str) -> bool {
    let Some((scheme, _)) = link.split_once(':') else {
        return false;
    };
    scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The address a link opens: a web or mail address in its normal form, or a
/// relative link resolved against `base`. A relative link never climbs out
/// of the repository. An in-page anchor (`#usage`), an address of another
/// kind, or a relative link without a base opens nothing.
pub fn resolve_link(link: &str, base: Option<&LinkBase>) -> Option<String> {
    if let Some(url) = normalised_link(link) {
        return Some(url);
    }
    let base = base?;
    let link = link.trim();
    if link.starts_with('#') || link.starts_with("//") || has_scheme(link) {
        return None;
    }
    let cut = link.find(['?', '#']).unwrap_or(link.len());
    let (path, rest) = link.split_at(cut);
    if path.is_empty() {
        return None;
    }
    let mut segments: Vec<&str> = if path.starts_with('/') {
        Vec::new()
    } else {
        base.dir.iter().map(String::as_str).collect()
    };
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            segment => segments.push(segment),
        }
    }
    let joined = url::Url::parse(&base.root)
        .ok()?
        .join(&format!("./{}{rest}", segments.join("/")))
        .ok()?;
    // Only an address inside the repository's files opens.
    let root = normalised_link(&base.root)?;
    normalised_link(joined.as_str()).filter(|url| url.starts_with(&root))
}

/// Text that is not Markdown, such as a `README.txt`: shown as written.
pub fn plain(source: &str) -> Vec<Block> {
    vec![Block::Code(shown_text(source).trim_end().to_string())]
}

fn is_inline_tag(tag: &Tag) -> bool {
    matches!(
        tag,
        Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Link { .. }
            | Tag::Image { .. }
            | Tag::Superscript
            | Tag::Subscript
    )
}

fn is_inline_end(tag: &TagEnd) -> bool {
    matches!(
        tag,
        TagEnd::Emphasis
            | TagEnd::Strong
            | TagEnd::Strikethrough
            | TagEnd::Link
            | TagEnd::Image
            | TagEnd::Superscript
            | TagEnd::Subscript
    )
}

/// How deep quotes and lists nest before the rest is kept at one level.
/// Reading, building and laying out the blocks all recurse, so without a
/// limit a line of a few thousand `>` overflows the stack.
const MAX_DEPTH: usize = 16;

#[derive(Default)]
struct InlineBuilder {
    out: RichText,
    bold: u32,
    italic: u32,
    strike: u32,
    /// Open links and images: where their text starts, and the address.
    open: Vec<(usize, String)>,
}

impl InlineBuilder {
    fn push(&mut self, text: &str, code: bool) {
        // A character reference such as `&#x202E;` turns into a hidden
        // character only here, after the source was cleaned.
        let text = &shown_text(text);
        if text.is_empty() {
            return;
        }
        let start = self.out.text.len();
        self.out.text.push_str(text);
        let end = self.out.text.len();
        let style = Inline {
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code,
        };
        if style == Inline::default() {
            return;
        }
        match self.out.styles.last_mut() {
            Some((range, last)) if *last == style && range.end == start => range.end = end,
            _ => self.out.styles.push((start..end, style)),
        }
    }

    fn start(&mut self, tag: &Tag) {
        match tag {
            Tag::Strong => self.bold += 1,
            Tag::Emphasis => self.italic += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                self.open.push((self.out.text.len(), dest_url.to_string()));
            }
            _ => {}
        }
    }

    fn end(&mut self, tag: &TagEnd, base: Option<&LinkBase>) {
        match tag {
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
            TagEnd::Link | TagEnd::Image => {
                let Some((start, url)) = self.open.pop() else {
                    return;
                };
                // A picture can't be shown, so its description stands in.
                if *tag == TagEnd::Image && start == self.out.text.len() {
                    self.push(&t!("markdown.image"), false);
                }
                let end = self.out.text.len();
                // Only an address that parses becomes a link, in its normal
                // form. A relative one opens the file in the repository.
                if let Some(url) = resolve_link(&url, base).filter(|_| start < end) {
                    // A linked picture: the outer link wins.
                    self.out.links.retain(|link| link.range.start < start);
                    self.out.links.push(Link {
                        range: start..end,
                        url,
                    });
                }
            }
            _ => {}
        }
    }

    /// Takes an event that belongs inside a block of text.
    fn feed(&mut self, event: Event, html: RawHtml, base: Option<&LinkBase>) {
        match event {
            Event::Text(text) => self.push(&text, false),
            Event::Code(text) | Event::InlineMath(text) | Event::DisplayMath(text) => {
                self.push(&text, true)
            }
            Event::SoftBreak => self.push(" ", false),
            Event::HardBreak => self.push("\n", false),
            Event::InlineHtml(tag) | Event::Html(tag) => match html {
                RawHtml::AsText => self.push(&tag, false),
                RawHtml::Strip if tag.to_ascii_lowercase().starts_with("<br") => {
                    self.push("\n", false)
                }
                RawHtml::Strip => {}
            },
            Event::TaskListMarker(done) => self.push(if done { "☑ " } else { "☐ " }, false),
            Event::FootnoteReference(name) => self.push(&format!("[{name}]"), false),
            Event::Start(tag) => self.start(&tag),
            Event::End(tag) => self.end(&tag, base),
            Event::Rule => {}
        }
    }

    fn is_blank(&self) -> bool {
        self.out.text.trim().is_empty()
    }

    fn finish(mut self) -> RichText {
        let end = self.out.text.trim_end().len();
        self.out.text.truncate(end);
        self.out.styles.retain_mut(|(range, _)| {
            range.end = range.end.min(end);
            range.start < range.end
        });
        self.out.links.retain_mut(|link| {
            link.range.end = link.range.end.min(end);
            link.range.start < link.range.end
        });
        self.out
    }
}

struct Reader<'a> {
    events: Parser<'a>,
    html: RawHtml,
    base: Option<&'a LinkBase>,
    /// How many quotes and list items the reader is inside.
    depth: usize,
}

impl Reader<'_> {
    /// Reads the blocks of a quote or list item, one level deeper.
    fn nested(&mut self) -> Vec<Block> {
        self.depth += 1;
        let blocks = self.blocks();
        self.depth -= 1;
        blocks
    }

    /// Reads blocks up to the end of the container they are in.
    fn blocks(&mut self) -> Vec<Block> {
        let mut out = Vec::new();
        // Containers opened past `MAX_DEPTH`: their blocks join this level,
        // and their ends don't end it.
        let mut flattened = 0usize;
        let flatten = self.depth >= MAX_DEPTH;
        // Text that sits straight in a list item, without a paragraph.
        let mut loose = InlineBuilder::default();
        fn flush(loose: &mut InlineBuilder, out: &mut Vec<Block>) {
            let text = std::mem::take(loose);
            if !text.is_blank() {
                out.push(Block::Paragraph(text.finish()));
            }
        }

        while let Some(event) = self.events.next() {
            match event {
                Event::Start(tag) if is_inline_tag(&tag) => loose.start(&tag),
                Event::End(tag) if is_inline_end(&tag) => loose.end(&tag, self.base),
                Event::Start(tag) => {
                    flush(&mut loose, &mut out);
                    match tag {
                        Tag::BlockQuote(_) | Tag::List(_) | Tag::Item if flatten => flattened += 1,
                        Tag::Paragraph => {
                            let text = self.inline();
                            if !text.text.is_empty() {
                                out.push(Block::Paragraph(text));
                            }
                        }
                        Tag::Heading { level, .. } => out.push(Block::Heading {
                            level: level as u8,
                            text: self.inline(),
                        }),
                        Tag::BlockQuote(_) => out.push(Block::Quote(self.nested())),
                        Tag::CodeBlock(_) => {
                            let code = self.raw_text();
                            out.push(Block::Code(code.trim_end().to_string()));
                        }
                        Tag::HtmlBlock => {
                            let raw = self.raw_text();
                            let text = match self.html {
                                RawHtml::AsText => raw.trim().to_string(),
                                RawHtml::Strip => strip_tags(&raw),
                            };
                            if !text.is_empty() {
                                out.push(Block::Paragraph(RichText {
                                    text,
                                    ..Default::default()
                                }));
                            }
                        }
                        Tag::List(start) => out.push(Block::List {
                            start,
                            items: self.list_items(),
                        }),
                        Tag::Table(_) => out.push(self.table()),
                        // Anything else: keep what is inside it.
                        _ if flatten => flattened += 1,
                        _ => out.extend(self.nested()),
                    }
                }
                Event::End(_) => {
                    flush(&mut loose, &mut out);
                    if flattened == 0 {
                        return out;
                    }
                    flattened -= 1;
                }
                Event::Rule => {
                    flush(&mut loose, &mut out);
                    out.push(Block::Rule);
                }
                other => loose.feed(other, self.html, self.base),
            }
        }
        flush(&mut loose, &mut out);
        out
    }

    /// Reads the text of a paragraph, heading or table cell up to its end.
    fn inline(&mut self) -> RichText {
        let mut builder = InlineBuilder::default();
        for event in self.events.by_ref() {
            match event {
                Event::End(tag) if !is_inline_end(&tag) => break,
                other => builder.feed(other, self.html, self.base),
            }
        }
        builder.finish()
    }

    /// Reads a code or HTML block as written, up to its end.
    fn raw_text(&mut self) -> String {
        let mut raw = String::new();
        for event in self.events.by_ref() {
            match event {
                Event::Text(text) | Event::Html(text) => raw.push_str(&text),
                Event::End(_) => break,
                _ => {}
            }
        }
        raw
    }

    fn list_items(&mut self) -> Vec<Vec<Block>> {
        let mut items = Vec::new();
        while let Some(event) = self.events.next() {
            match event {
                Event::Start(Tag::Item) => items.push(self.nested()),
                Event::End(_) => break,
                _ => {}
            }
        }
        items
    }

    fn table(&mut self) -> Block {
        let mut head = Vec::new();
        let mut rows = Vec::new();
        while let Some(event) = self.events.next() {
            match event {
                Event::Start(Tag::TableHead) => head = self.cells(),
                Event::Start(Tag::TableRow) => rows.push(self.cells()),
                Event::End(_) => break,
                _ => {}
            }
        }
        Block::Table { head, rows }
    }

    fn cells(&mut self) -> Vec<RichText> {
        let mut cells = Vec::new();
        while let Some(event) = self.events.next() {
            match event {
                Event::Start(Tag::TableCell) => cells.push(self.inline()),
                Event::End(_) => break,
                _ => {}
            }
        }
        cells
    }
}

/// Drops HTML tags and comments and keeps the words, on one line.
fn strip_tags(html: &str) -> String {
    let mut text = String::new();
    let mut rest = html;
    while let Some(open) = rest.find('<') {
        text.push_str(&rest[..open]);
        rest = &rest[open..];
        let close = if rest.starts_with("<!--") {
            rest.find("-->").map(|at| at + 3)
        } else {
            rest.find('>').map(|at| at + 1)
        };
        match close {
            Some(close) => {
                text.push(' ');
                rest = &rest[close..];
            }
            None => {
                rest = "";
            }
        }
    }
    text.push_str(rest);
    let text = text
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

// --- Text size ---

/// The text sizes the reading pane steps through, as factors of the normal
/// size.
pub const TEXT_SCALES: [f32; 9] = [0.8, 0.9, 1.0, 1.1, 1.25, 1.4, 1.6, 1.8, 2.0];

// The reading pane's text size. Tests each run on their own thread, so there
// it is per thread.
#[cfg(not(test))]
static SCALE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

#[cfg(test)]
thread_local! {
    static SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.) };
}

/// The reading pane's text size, as a factor of the normal size.
pub fn text_scale() -> f32 {
    #[cfg(not(test))]
    return f32::from_bits(SCALE.load(std::sync::atomic::Ordering::Relaxed));
    #[cfg(test)]
    return SCALE.with(|scale| scale.get());
}

/// Sets the reading pane's text size, to the nearest of `TEXT_SCALES`.
pub fn set_text_scale(scale: f32) {
    let scale = nearest_scale(scale);
    #[cfg(not(test))]
    SCALE.store(scale.to_bits(), std::sync::atomic::Ordering::Relaxed);
    #[cfg(test)]
    SCALE.with(|cell| cell.set(scale));
}

/// The step of `TEXT_SCALES` nearest to `scale`.
pub fn nearest_scale(scale: f32) -> f32 {
    if !scale.is_finite() {
        return 1.;
    }
    TEXT_SCALES
        .into_iter()
        .min_by(|a, b| (a - scale).abs().total_cmp(&(b - scale).abs()))
        .unwrap_or(1.)
}

/// The next text size up (`steps` 1) or down (-1) from `scale`, kept within
/// `TEXT_SCALES`.
pub fn step_scale(scale: f32, steps: isize) -> f32 {
    let at = TEXT_SCALES
        .iter()
        .position(|step| *step == nearest_scale(scale))
        .unwrap_or(2) as isize;
    let to = (at + steps).clamp(0, TEXT_SCALES.len() as isize - 1);
    TEXT_SCALES[to as usize]
}

/// `size` pixels at the reading pane's text size.
pub fn scaled(size: f32) -> Pixels {
    px(size * text_scale())
}

// --- View ---

/// The button on a code block that copies the whole block, even when a long
/// one is drawn in parts. It says "Copied" for a moment afterwards.
pub struct CodeCopy {
    code: SharedString,
    copied: bool,
    /// Bumped on each copy, so only the last one's timer puts the name back.
    generation: u64,
}

/// How long the button says "Copied".
const COPIED_TIME: std::time::Duration = std::time::Duration::from_millis(1800);

impl CodeCopy {
    pub fn new(code: impl Into<SharedString>) -> Self {
        Self {
            code: code.into(),
            copied: false,
            generation: 0,
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.code.to_string()));
        self.copied = true;
        self.generation += 1;
        let generation = self.generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_TIME).await;
            this.update(cx, |this, cx| {
                if this.generation == generation {
                    this.copied = false;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

impl Render for CodeCopy {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (name, label, icon) = if self.copied {
            (
                t!("code.copied"),
                t!("code.copied_short"),
                "icons/check.svg",
            )
        } else {
            (t!("code.copy"), t!("code.copy_short"), "icons/copy.svg")
        };
        div()
            .id("code-copy")
            .debug_selector(|| "code-copy".to_string())
            .tab_index(0)
            .role(Role::Button)
            .aria_label(name)
            .focus_visible(|mut style| {
                style.box_shadow = Some(vec![crate::app::focus_ring()]);
                style
            })
            .absolute()
            .top(px(6.))
            .right(px(6.))
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .h(px(22.))
            .rounded_md()
            .border_1()
            .border_color(theme::border())
            .bg(theme::bg())
            .text_size(px(11.))
            .line_height(px(16.))
            .text_color(theme::text_dim())
            .cursor_pointer()
            .hover(|style| style.text_color(theme::text()))
            .child(
                svg()
                    .path(icon)
                    .size(px(12.))
                    .flex_shrink_0()
                    .text_color(theme::text_dim()),
            )
            .child(label)
            .on_click(cx.listener(|this, _, _, cx| this.copy(cx)))
    }
}

/// A block with the entities that make its text selectable.
pub enum Node {
    Heading(u8, Entity<SelectableText>),
    Paragraph(Entity<SelectableText>),
    /// A code block, or one part of a long one, and the copy button the
    /// block's first part carries.
    Code(Entity<SelectableText>, Option<Entity<CodeCopy>>),
    Quote(Vec<Node>),
    List {
        start: Option<u64>,
        items: Vec<Vec<Node>>,
    },
    Table {
        head: Vec<Entity<SelectableText>>,
        rows: Vec<Vec<Entity<SelectableText>>>,
    },
    Rule,
    /// A long document that draws only the blocks near the view.
    Document(Entity<Document>),
}

fn highlight(style: Inline) -> HighlightStyle {
    HighlightStyle {
        font_weight: style.bold.then_some(FontWeight::BOLD),
        font_style: style.italic.then_some(FontStyle::Italic),
        strikethrough: style.strike.then_some(StrikethroughStyle {
            thickness: px(1.),
            color: None,
        }),
        color: style.code.then_some(theme::code_text()),
        background_color: style.code.then_some(theme::surface()),
        ..Default::default()
    }
}

/// The text's links, and the addresses written out in it that are not
/// already a link or inside inline code.
fn with_bare_links(rich: &RichText) -> Vec<Link> {
    let overlaps = |a: &Range<usize>, b: &Range<usize>| a.start < b.end && b.start < a.end;
    let mut links = rich.links.clone();
    for found in find_links(&rich.text) {
        let taken = links.iter().any(|link| overlaps(&link.range, &found.range));
        let in_code = rich
            .styles
            .iter()
            .any(|(range, style)| style.code && overlaps(range, &found.range));
        if !taken && !in_code {
            links.push(found);
        }
    }
    links
}

fn text_entity(rich: &RichText, window: &mut Window, cx: &mut App) -> Entity<SelectableText> {
    let styles = rich
        .styles
        .iter()
        .map(|(range, style)| (range.clone(), highlight(*style)))
        .collect();
    let links = with_bare_links(rich);
    cx.new(|cx| {
        let mut text = SelectableText::new("md-text", window, cx);
        text.set_rich(rich.text.clone(), styles, links, cx);
        text
    })
}

pub fn build(blocks: &[Block], window: &mut Window, cx: &mut App) -> Vec<Node> {
    blocks
        .iter()
        .map(|block| match block {
            Block::Heading { level, text } => {
                let entity = text_entity(text, window, cx);
                entity.update(cx, |text, _| text.set_heading(*level as usize));
                Node::Heading(*level, entity)
            }
            Block::Paragraph(text) => Node::Paragraph(text_entity(text, window, cx)),
            Block::Code(code) => Node::Code(
                cx.new(|cx| {
                    let mut text = SelectableText::new("md-code", window, cx);
                    text.set_code();
                    text.set_rich(code.clone(), Vec::new(), Vec::new(), cx);
                    text
                }),
                Some(cx.new(|_| CodeCopy::new(code.clone()))),
            ),
            Block::Quote(blocks) => Node::Quote(build(blocks, window, cx)),
            Block::List { start, items } => Node::List {
                start: *start,
                items: items.iter().map(|item| build(item, window, cx)).collect(),
            },
            Block::Table { head, rows } => {
                let mut cells = |row: &Vec<RichText>| {
                    row.iter()
                        .map(|cell| text_entity(cell, window, cx))
                        .collect::<Vec<_>>()
                };
                Node::Table {
                    head: cells(head),
                    rows: rows.iter().map(&mut cells).collect(),
                }
            }
            Block::Rule => Node::Rule,
        })
        .collect()
}

pub fn render(nodes: &[Node]) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_3()
        .text_size(scaled(14.))
        .line_height(scaled(22.))
        .children(nodes.iter().map(render_node))
}

fn render_node(node: &Node) -> AnyElement {
    render_part(node, Seam::default())
}

/// The frame of a code block, or of one part of a long one: parts that
/// continue each other draw as one block, without a border or gap between.
fn code_frame(seam: Seam) -> Div {
    div()
        .px_3()
        .border_l_1()
        .border_r_1()
        .border_color(theme::border())
        .bg(theme::surface())
        .font_family(theme::mono_font())
        .text_size(scaled(12.5))
        .line_height(scaled(19.))
        .when(!seam.joins_previous, |el| {
            el.pt_3().border_t_1().rounded_t_md()
        })
        .when(!seam.joins_next, |el| el.pb_3().border_b_1().rounded_b_md())
}

/// Draws a block, or one part of a long block as `seam` says.
fn render_part(node: &Node, seam: Seam) -> AnyElement {
    match node {
        Node::Heading(level, text) => {
            let (size, line) = match level {
                1 => (22., 30.),
                2 => (18., 26.),
                3 => (16., 24.),
                _ => (14., 22.),
            };
            div()
                .mt_2()
                .text_size(scaled(size))
                .line_height(scaled(line))
                .font_weight(FontWeight::SEMIBOLD)
                .when(*level <= 2, |el| {
                    el.pb_1().border_b_1().border_color(theme::border())
                })
                .child(text.clone())
                .into_any_element()
        }
        Node::Paragraph(text) => div().child(text.clone()).into_any_element(),
        Node::Code(text, copy) => code_frame(seam)
            .relative()
            .child(text.clone())
            // Only the block's first part has one; it copies all of it.
            .children(copy.clone().filter(|_| !seam.joins_previous))
            .into_any_element(),
        Node::Quote(nodes) => div()
            .pl_4()
            .border_l_2()
            .border_color(theme::border())
            .text_color(theme::text_dim())
            .child(render(nodes))
            .into_any_element(),
        Node::List { start, items } => div()
            .flex()
            .flex_col()
            .gap_1()
            .children(items.iter().enumerate().map(|(ix, item)| {
                let marker = match start {
                    Some(first) => format!("{}.", first + ix as u64),
                    None => "•".to_string(),
                };
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .min_w(px(18.))
                            .text_color(theme::text_dim())
                            .child(marker),
                    )
                    .child(div().flex_1().min_w_0().child(render(item).gap_1()))
            }))
            .into_any_element(),
        Node::Table { head, rows } => {
            let row = |cells: &Vec<Entity<SelectableText>>| {
                div()
                    .flex()
                    .border_b_1()
                    .border_color(theme::border())
                    .children(cells.iter().map(|cell| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .px_3()
                            .py(px(6.))
                            .child(cell.clone())
                    }))
            };
            div()
                .border_l_1()
                .border_r_1()
                .border_color(theme::border())
                .when(!seam.joins_previous, |el| el.border_t_1().rounded_t_md())
                .when(!seam.joins_next, |el| el.border_b_1().rounded_b_md())
                .overflow_hidden()
                .text_size(scaled(13.))
                .line_height(scaled(20.))
                // Later parts of a long table have no head of their own.
                .when(!head.is_empty(), |el| {
                    el.child(
                        row(head)
                            .bg(theme::surface())
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                })
                .children(rows.iter().map(row))
                .into_any_element()
        }
        Node::Rule => div()
            .my_2()
            .h(px(1.))
            .bg(theme::border())
            .into_any_element(),
        Node::Document(document) => document.clone().into_any_element(),
    }
}

// --- Long documents ---

/// Space between top-level blocks, as `render` leaves with `gap_3`.
const BLOCK_GAP: f32 = 12.;
/// Space between a list's items, as `render_part` leaves with `gap_1`.
const ITEM_GAP: f32 = 4.;
/// A long code block or plain-text README is drawn in parts of this many
/// lines, or of `PART_BYTES`, whichever comes first, so only the parts near
/// the view are laid out.
const PART_LINES: usize = 100;
const PART_BYTES: usize = 8_000;
/// A long list or table is drawn in parts of this many items or rows.
const PART_ITEMS: usize = 50;

/// How one drawn part of a long block joins the parts around it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seam {
    /// The part before is the same block: no top edge.
    pub joins_previous: bool,
    /// The part after is the same block: no bottom edge, no gap.
    pub joins_next: bool,
}

/// Splits long code blocks, lists and tables at the top level into parts
/// drawn one after another as one block. Each part is selected on its own.
#[cfg(test)]
pub fn split_long(blocks: Vec<Block>) -> (Vec<Block>, Vec<Seam>) {
    let (blocks, seams, _) = split_keeping_code(blocks);
    (blocks, seams)
}

/// `split_long`, and for the first part of each code block split in parts,
/// the whole block's text, which its copy button copies.
fn split_keeping_code(blocks: Vec<Block>) -> (Vec<Block>, Vec<Seam>, Vec<Option<SharedString>>) {
    let mut out = Vec::with_capacity(blocks.len());
    let mut seams = Vec::with_capacity(blocks.len());
    let mut whole = Vec::with_capacity(blocks.len());
    for block in blocks {
        let mut code_text = None;
        let parts: Vec<Block> = match block {
            Block::Code(code) => {
                let parts: Vec<Block> = split_code(&code).into_iter().map(Block::Code).collect();
                if parts.len() > 1 {
                    code_text = Some(SharedString::from(code));
                }
                parts
            }
            Block::List { start, items } if items.len() > PART_ITEMS => {
                let mut parts = Vec::new();
                let mut items = items.into_iter().peekable();
                let mut offset = 0u64;
                while items.peek().is_some() {
                    let part: Vec<_> = items.by_ref().take(PART_ITEMS).collect();
                    let count = part.len() as u64;
                    parts.push(Block::List {
                        start: start.map(|first| first.saturating_add(offset)),
                        items: part,
                    });
                    offset += count;
                }
                parts
            }
            Block::Table { head, rows } if rows.len() > PART_ITEMS => {
                let mut parts = Vec::new();
                let mut head = Some(head);
                let mut rows = rows.into_iter().peekable();
                while rows.peek().is_some() {
                    parts.push(Block::Table {
                        head: head.take().unwrap_or_default(),
                        rows: rows.by_ref().take(PART_ITEMS).collect(),
                    });
                }
                parts
            }
            other => vec![other],
        };
        let last = parts.len().saturating_sub(1);
        for (ix, part) in parts.into_iter().enumerate() {
            out.push(part);
            seams.push(Seam {
                joins_previous: ix > 0,
                joins_next: ix < last,
            });
            whole.push(if ix == 0 { code_text.take() } else { None });
        }
    }
    (out, seams, whole)
}

/// The text of a code block in parts of at most `PART_LINES` lines and
/// `PART_BYTES` bytes. A line longer than that is cut at a character.
fn split_code(code: &str) -> Vec<String> {
    if code.len() <= PART_BYTES && code.bytes().filter(|b| *b == b'\n').count() < PART_LINES {
        return vec![code.to_string()];
    }
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut lines = 0;
    for line in code.split('\n') {
        for piece in pieces(line, PART_BYTES) {
            if lines > 0 && (lines >= PART_LINES || part.len() + 1 + piece.len() > PART_BYTES) {
                parts.push(std::mem::take(&mut part));
                lines = 0;
            }
            if lines > 0 {
                part.push('\n');
            }
            part.push_str(piece);
            lines += 1;
        }
    }
    parts.push(part);
    parts
}

/// `line` in pieces of at most `max` bytes, cut at characters. An empty line
/// is one empty piece.
fn pieces(line: &str, max: usize) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut rest = line;
    while rest.len() > max {
        let mut end = max;
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        let (piece, after) = rest.split_at(end.max(1));
        pieces.push(piece);
        rest = after;
    }
    pieces.push(rest);
    pieces
}
/// How far above and below the view blocks are drawn, so a scroll shows
/// drawn text before the next frame measures the new place.
const OVERSCAN: f32 = 1000.;
/// What is taken to be in view before the first paint says.
const FIRST_VIEW: f32 = 1200.;

/// A README or other long Markdown. Its top-level blocks are given their
/// entities and laid out only near the part of the pane in view; the rest
/// is empty space of their measured, or else estimated, height. A README of
/// thousands of blocks then costs about as much per frame as a short one.
pub struct Document {
    blocks: Vec<Block>,
    /// How each block joins its neighbours: long blocks are split in parts.
    seams: Vec<Seam>,
    /// The whole text of a code block split in parts, at its first part.
    whole_code: Vec<Option<SharedString>>,
    /// The text size the heights were measured at.
    scale: f32,
    /// Built the first time a block comes near the view, then kept, so a
    /// selection survives scrolling away and back.
    nodes: Vec<Option<Node>>,
    /// Each block's height with the gap below it, once it has been laid out
    /// at `width`.
    heights: Vec<Option<Pixels>>,
    width: Option<Pixels>,
    /// The part of the document in view at the last paint, measured from
    /// its top.
    view_top: Pixels,
    view_bottom: Pixels,
    /// The blocks the last render drew, and the space above them.
    drawn: std::ops::Range<usize>,
    drawn_top: Pixels,
}

impl Document {
    /// A document of `blocks`, with long code blocks, lists and tables split
    /// so only the parts near the view are drawn.
    pub fn new(blocks: Vec<Block>) -> Self {
        let (blocks, seams, whole_code) = split_keeping_code(blocks);
        let count = blocks.len();
        Self {
            blocks,
            seams,
            whole_code,
            scale: text_scale(),
            nodes: (0..count).map(|_| None).collect(),
            heights: vec![None; count],
            width: None,
            view_top: px(0.),
            view_bottom: px(FIRST_VIEW),
            drawn: 0..0,
            drawn_top: px(0.),
        }
    }

    #[cfg(test)]
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    #[cfg(test)]
    /// The top-level blocks the last frame laid out.
    pub fn drawn(&self) -> std::ops::Range<usize> {
        self.drawn.clone()
    }

    #[cfg(test)]
    pub fn seams(&self) -> &[Seam] {
        &self.seams
    }

    /// The space below block `ix`: none after the last block, and the
    /// block's own spacing between parts of one block.
    fn gap_after(&self, ix: usize) -> f32 {
        if ix + 1 >= self.blocks.len() {
            0.
        } else if self.seams[ix].joins_next {
            match self.blocks[ix] {
                Block::List { .. } => ITEM_GAP,
                _ => 0.,
            }
        } else {
            BLOCK_GAP
        }
    }

    fn height(&self, ix: usize) -> Pixels {
        self.heights[ix].unwrap_or_else(|| {
            // Text at another size takes as much more room, and fits as
            // much less on a line.
            let width = f32::from(self.width.unwrap_or(px(700.))) / self.scale;
            px(estimate(&self.blocks[ix], self.seams[ix], width) * self.scale + self.gap_after(ix))
        })
    }

    /// The blocks within `OVERSCAN` of the view, and the space above them.
    fn in_view(&self) -> (std::ops::Range<usize>, Pixels) {
        let from = self.view_top - px(OVERSCAN);
        let to = self.view_bottom + px(OVERSCAN);
        let mut top = px(0.);
        let mut start = None;
        let mut start_top = px(0.);
        for ix in 0..self.blocks.len() {
            let bottom = top + self.height(ix);
            if start.is_none() && bottom > from {
                start = Some(ix);
                start_top = top;
            }
            if top >= to {
                return (start.unwrap_or(ix)..ix, start_top);
            }
            top = bottom;
        }
        let len = self.blocks.len();
        (start.unwrap_or(len)..len, start_top)
    }

    /// Takes the drawn blocks' sizes and where the view is from the frame
    /// being painted, and draws again if that changes what should be drawn.
    fn measured(&mut self, children: Vec<Bounds<Pixels>>, window: &Window, cx: &mut Context<Self>) {
        let Some(first) = children.first() else {
            return;
        };
        let mut changed = false;
        if self.width != Some(first.size.width) {
            // Text wraps differently at another width.
            self.width = Some(first.size.width);
            self.heights.iter_mut().for_each(|height| *height = None);
            changed = true;
        }
        for (ix, bounds) in self.drawn.clone().zip(&children) {
            if self.heights[ix] != Some(bounds.size.height) {
                self.heights[ix] = Some(bounds.size.height);
                changed = true;
            }
        }
        let top = first.top() - self.drawn_top;
        let view = window.content_mask().bounds;
        let (view_top, view_bottom) = (view.top() - top, view.bottom() - top);
        if (view_top, view_bottom) != (self.view_top, self.view_bottom) {
            self.view_top = view_top;
            self.view_bottom = view_bottom;
            changed = true;
        }
        if changed && self.in_view().0 != self.drawn {
            cx.notify();
        }
    }
}

impl Render for Document {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.scale != text_scale() {
            // The text size changed: every height is measured again.
            self.scale = text_scale();
            self.heights.iter_mut().for_each(|height| *height = None);
        }
        let (range, top) = self.in_view();
        for ix in range.clone() {
            if self.nodes[ix].is_none() {
                let mut node = build(std::slice::from_ref(&self.blocks[ix]), window, cx).pop();
                // A part of a long code block: the first part's button copies
                // the whole block, and the others have none.
                if let Some(Node::Code(_, copy)) = &mut node
                    && (self.seams[ix].joins_previous || self.whole_code[ix].is_some())
                {
                    *copy = self.whole_code[ix]
                        .clone()
                        .map(|code| cx.new(|_| CodeCopy::new(code)));
                }
                self.nodes[ix] = node;
            }
        }
        let bottom: Pixels = (range.end..self.blocks.len())
            .map(|ix| self.height(ix))
            .sum();
        self.drawn = range.clone();
        self.drawn_top = top;
        let this = cx.entity().downgrade();
        div()
            .flex()
            .flex_col()
            .child(div().h(top))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .on_children_prepainted(move |children, window, cx| {
                        this.update(cx, |this, cx| this.measured(children, window, cx))
                            .ok();
                    })
                    .children(range.map(|ix| {
                        let seam = self.seams[ix];
                        div()
                            .pb(px(self.gap_after(ix)))
                            .children(self.nodes[ix].as_ref().map(|node| render_part(node, seam)))
                    })),
            )
            .child(div().h(bottom))
    }
}

/// A guess at a block's height before it is laid out, from its length.
fn estimate(block: &Block, seam: Seam, width: f32) -> f32 {
    let lines = |text: &str, char_width: f32| {
        let per_line = (width / char_width).max(10.);
        text.split('\n')
            .map(|line| (line.chars().count() as f32 / per_line).ceil().max(1.))
            .sum::<f32>()
    };
    match block {
        Block::Heading { level, text } => {
            let line = match level {
                1 => 30.,
                2 => 26.,
                3 => 24.,
                _ => 22.,
            };
            8. + lines(&text.text, 9.) * line + if *level <= 2 { 5. } else { 0. }
        }
        Block::Paragraph(text) => lines(&text.text, 7.5) * 22.,
        Block::Code(code) => {
            let edges = [seam.joins_previous, seam.joins_next]
                .iter()
                .filter(|joins| !**joins)
                .count();
            13. * edges as f32 + lines(code, 7.5) * 19.
        }
        Block::Quote(inner) => inner
            .iter()
            .map(|block| estimate(block, Seam::default(), width - 16.) + BLOCK_GAP)
            .sum::<f32>(),
        Block::List { items, .. } => items
            .iter()
            .flat_map(|item| item.iter())
            .map(|block| estimate(block, Seam::default(), width - 26.) + 4.)
            .sum::<f32>(),
        Block::Table { head, rows } => {
            34. * (rows.len() as f32 + f32::from(u8::from(!head.is_empty())))
        }
        Block::Rule => 17.,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(blocks: &[Block], ix: usize) -> &RichText {
        match &blocks[ix] {
            Block::Paragraph(text) | Block::Heading { text, .. } => text,
            other => panic!("block {ix} has no text: {other:?}"),
        }
    }

    #[test]
    fn headings_emphasis_code_and_links() {
        let blocks = parse(
            "# Title\n\nSome **bold**, *slanted* and `code` with a [link](https://example.org).\nSame paragraph.",
            RawHtml::Strip,
        );
        assert!(matches!(&blocks[0], Block::Heading { level: 1, text } if text.text == "Title"));
        let body = text(&blocks, 1);
        assert_eq!(
            body.text,
            "Some bold, slanted and code with a link. Same paragraph."
        );
        let styled: Vec<(&str, Inline)> = body
            .styles
            .iter()
            .map(|(range, style)| (&body.text[range.clone()], *style))
            .collect();
        assert_eq!(styled.len(), 3);
        assert!(
            styled[0]
                == (
                    "bold",
                    Inline {
                        bold: true,
                        ..Default::default()
                    }
                )
        );
        assert!(styled[1].1.italic && styled[1].0 == "slanted");
        assert!(styled[2].1.code && styled[2].0 == "code");
        assert_eq!(body.links.len(), 1);
        assert_eq!(&body.text[body.links[0].range.clone()], "link");
        assert_eq!(body.links[0].url, "https://example.org/");
    }

    #[test]
    fn lists_nest_and_keep_their_numbers() {
        let blocks = parse(
            "- one\n- two\n  - inner\n\n3. three\n4. four\n\n- [x] done\n",
            RawHtml::Strip,
        );
        let Block::List { start: None, items } = &blocks[0] else {
            panic!("expected a bullet list")
        };
        assert_eq!(items.len(), 2);
        assert_eq!(text(&items[0], 0).text, "one");
        assert!(matches!(&items[1][1], Block::List { items, .. } if items.len() == 1));
        assert!(matches!(&blocks[1], Block::List { start: Some(3), items } if items.len() == 2));
        let Block::List { items, .. } = &blocks[2] else {
            panic!("expected a task list")
        };
        assert_eq!(text(&items[0], 0).text, "☑ done");
    }

    #[test]
    fn code_blocks_quotes_rules_and_tables() {
        let blocks = parse(
            "```sh\ncargo run\n  --release\n```\n\n> quoted\n\n---\n\n| a | b |\n|---|---|\n| 1 | **2** |\n",
            RawHtml::Strip,
        );
        assert_eq!(blocks[0], Block::Code("cargo run\n  --release".to_string()));
        assert!(matches!(&blocks[1], Block::Quote(inner) if text(inner, 0).text == "quoted"));
        assert_eq!(blocks[2], Block::Rule);
        let Block::Table { head, rows } = &blocks[3] else {
            panic!("expected a table")
        };
        assert_eq!(
            head.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0][1].text, "2");
        assert!(rows[0][1].styles[0].1.bold);
    }

    #[test]
    fn html_is_stripped_for_readmes_and_kept_for_descriptions() {
        let source = "<p align=\"center\"><!-- logo --><b>Radar</b> &amp; friends</p>\n\nLine<br>break and <kbd>Ctrl</kbd>";
        let stripped = parse(source, RawHtml::Strip);
        assert_eq!(text(&stripped, 0).text, "Radar & friends");
        assert_eq!(text(&stripped, 1).text, "Line\nbreak and Ctrl");
        let kept = parse(source, RawHtml::AsText);
        assert!(text(&kept, 0).text.starts_with("<p align=\"center\">"));
        assert_eq!(text(&kept, 1).text, "Line<br>break and <kbd>Ctrl</kbd>");
    }

    #[test]
    fn images_become_links_and_relative_links_stay_text() {
        let blocks = parse(
            "![Build status](https://ci.example/badge.svg) ![](https://x.example/a.png) [docs](docs/guide.md)",
            RawHtml::Strip,
        );
        let body = text(&blocks, 0);
        assert_eq!(body.text, "Build status image docs");
        assert_eq!(body.links.len(), 2);
        assert_eq!(&body.text[body.links[1].range.clone()], "image");
    }

    #[test]
    fn relative_links_and_pictures_open_the_file_in_the_repository() {
        let root = "https://radicle.network/nodes/iris.radicle.network/rad:z1/tree/";
        let base = LinkBase {
            root: root.to_string(),
            dir: Vec::new(),
        };
        let blocks = parse_in(
            "[guide](docs/guide.md) [x](./x.md#part) [up](../../y) [top](/z/a.md) \
             [here](#usage) [js](javascript:alert(1)) ![Logo](assets/logo.png) \
             [web](https://example.org)",
            RawHtml::Strip,
            Some(&base),
        );
        let body = text(&blocks, 0);
        let links: Vec<(&str, String)> = body
            .links
            .iter()
            .map(|link| (&body.text[link.range.clone()], link.url.clone()))
            .collect();
        assert_eq!(
            links,
            [
                ("guide", format!("{root}docs/guide.md")),
                ("x", format!("{root}x.md#part")),
                ("up", format!("{root}y")),
                ("top", format!("{root}z/a.md")),
                ("Logo", format!("{root}assets/logo.png")),
                ("web", "https://example.org/".to_string()),
            ]
        );
        // An anchor in the page and an address of another kind stay text.
        assert!(body.text.contains("here") && body.text.contains("js"));

        // From a README in a folder, links start in that folder.
        let base = LinkBase {
            root: root.to_string(),
            dir: vec!["docs".to_string()],
        };
        assert_eq!(
            resolve_link("guide.md", Some(&base)),
            Some(format!("{root}docs/guide.md"))
        );
        assert_eq!(
            resolve_link("../README.md", Some(&base)),
            Some(format!("{root}README.md"))
        );
        assert_eq!(
            resolve_link("a b.md", Some(&base)),
            Some(format!("{root}docs/a%20b.md"))
        );
        assert_eq!(resolve_link("docs/guide.md", None), None);
        assert_eq!(resolve_link("//evil.example/x", Some(&base)), None);
    }

    #[test]
    fn text_sizes_step_within_limits() {
        assert_eq!(step_scale(1., 1), 1.1);
        assert_eq!(step_scale(1., -1), 0.9);
        assert_eq!(step_scale(2., 1), 2.);
        assert_eq!(step_scale(0.8, -1), 0.8);
        // A size between the steps, or out of range, moves from the nearest.
        assert_eq!(nearest_scale(1.3), 1.25);
        assert_eq!(nearest_scale(9.), 2.);
        assert_eq!(nearest_scale(f32::NAN), 1.);
        assert_eq!(step_scale(1.3, 1), 1.4);
    }

    /// How many quotes and list items deep the blocks go.
    fn depth(blocks: &[Block]) -> usize {
        blocks
            .iter()
            .map(|block| match block {
                Block::Quote(inner) => 1 + depth(inner),
                Block::List { items, .. } => 1 + items.iter().map(|i| depth(i)).max().unwrap_or(0),
                _ => 0,
            })
            .max()
            .unwrap_or(0)
    }

    /// Parses on a thread with a small stack, as a release build's main
    /// thread could have, so a deep recursion fails here and not by luck.
    fn parse_on_small_stack(source: String) -> Vec<Block> {
        std::thread::Builder::new()
            .stack_size(1024 * 1024)
            .spawn(move || parse(&source, RawHtml::Strip))
            .unwrap()
            .join()
            .unwrap()
    }

    #[test]
    fn deep_nesting_is_flattened_and_keeps_the_text() {
        let quotes = parse_on_small_stack(format!("{} deep", ">".repeat(5000)));
        assert!(depth(&quotes) <= MAX_DEPTH, "{}", depth(&quotes));
        fn last_text(blocks: &[Block]) -> String {
            match blocks.last() {
                Some(Block::Quote(inner)) => last_text(inner),
                Some(Block::List { items, .. }) => last_text(items.last().unwrap()),
                Some(Block::Paragraph(text)) => text.text.clone(),
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(last_text(&quotes), "deep");

        let lists = parse_on_small_stack(format!("{}item\n\nafter", "> - ".repeat(3000)));
        assert!(depth(&lists) <= MAX_DEPTH + 1, "{}", depth(&lists));
        assert_eq!(last_text(&lists), "after");

        // Shallow nesting is kept as it is.
        let shallow = parse(">>> three", RawHtml::Strip);
        assert_eq!(depth(&shallow), 3);
    }

    #[test]
    fn link_schemes_are_compared_without_case() {
        let blocks = parse(
            "[a](HTTPS://example.org) [b](Mailto:me@example.org) [c](File:///etc/passwd)",
            RawHtml::Strip,
        );
        let urls: Vec<&str> = text(&blocks, 0)
            .links
            .iter()
            .map(|link| link.url.as_str())
            .collect();
        assert_eq!(urls, ["https://example.org/", "mailto:me@example.org"]);
    }

    #[test]
    fn links_open_in_their_normal_form_or_not_at_all() {
        let blocks = parse(
            "[a](HTTPS://ExAmple.ORG:443/a/../b?q=1) [b](https://bücher.example/x y) \
             [c](https://exa%mple.org) [d](http://[::1) [e](https:/missing-slash.example) \
             [f](javascript:alert(1)) [g](https://)",
            RawHtml::Strip,
        );
        let body = text(&blocks, 0);
        let links: Vec<(&str, &str)> = body
            .links
            .iter()
            .map(|link| (&body.text[link.range.clone()], link.url.as_str()))
            .collect();
        assert_eq!(
            links,
            [
                ("a", "https://example.org/b?q=1"),
                ("e", "https://missing-slash.example/"),
            ]
        );
        // `b` has a space, so Markdown never read it as a link at all; with
        // the space written out it opens with the name in its `xn--` form.
        let blocks = parse("[b](https://bücher.example/x%20y)", RawHtml::Strip);
        assert_eq!(
            text(&blocks, 0).links[0].url,
            "https://xn--bcher-kva.example/x%20y"
        );
    }

    #[test]
    fn hidden_characters_are_taken_out_of_readmes() {
        let blocks = parse(
            "# Read\u{202E}me\n\nSee [gpj.exe\u{202E}](https://example.org) and &#x202E;this&#8238;\u{7}.\n\n```\ncode\u{2066} here\n```",
            RawHtml::Strip,
        );
        assert!(matches!(&blocks[0], Block::Heading { text, .. } if text.text == "Readme"));
        let body = text(&blocks, 1);
        assert_eq!(body.text, "See gpj.exe and this.");
        assert_eq!(&body.text[body.links[0].range.clone()], "gpj.exe");
        assert_eq!(blocks[2], Block::Code("code here".to_string()));
        assert_eq!(
            plain("a\u{202D}b\r\n\tc\u{0}"),
            vec![Block::Code("ab\n\tc".to_string())]
        );
    }

    #[test]
    fn addresses_in_inline_code_are_not_links() {
        let blocks = parse(
            "Run `curl https://example.org/install` or see https://example.org/docs",
            RawHtml::Strip,
        );
        let urls: Vec<String> = with_bare_links(text(&blocks, 0))
            .into_iter()
            .map(|link| link.url)
            .collect();
        assert_eq!(urls, ["https://example.org/docs"]);
    }

    #[test]
    fn plain_text_is_kept_as_written() {
        assert_eq!(plain("a\n  b\n"), vec![Block::Code("a\n  b".to_string())]);
    }

    #[test]
    fn a_long_code_block_is_split_into_parts_that_join() {
        let code: String = (0..250).map(|n| format!("line {n}\n")).collect();
        let (blocks, seams) = split_long(plain(&code));
        assert_eq!(blocks.len(), 3);
        let texts: Vec<&str> = blocks
            .iter()
            .map(|block| match block {
                Block::Code(text) => text.as_str(),
                other => panic!("expected code, got {other:?}"),
            })
            .collect();
        assert!(texts[0].starts_with("line 0\n") && texts[0].ends_with("line 99"));
        assert!(texts[2].ends_with("line 249"));
        // Joined again, the parts are the text as written.
        assert_eq!(texts.join("\n"), code.trim_end());
        assert_eq!(
            seams,
            [
                Seam {
                    joins_previous: false,
                    joins_next: true
                },
                Seam {
                    joins_previous: true,
                    joins_next: true
                },
                Seam {
                    joins_previous: true,
                    joins_next: false
                },
            ]
        );

        // A short one is left whole.
        let (blocks, seams) = split_long(plain("a\nb"));
        assert_eq!(blocks, plain("a\nb"));
        assert_eq!(seams, [Seam::default()]);
    }

    #[test]
    fn very_long_lines_are_cut_at_a_character() {
        let line = "é".repeat(PART_BYTES);
        let parts = split_code(&line);
        assert!(parts.len() >= 2);
        assert!(parts.iter().all(|part| part.len() <= PART_BYTES));
        assert_eq!(parts.concat(), line);
    }

    #[test]
    fn a_long_list_is_split_and_keeps_its_numbers() {
        let source: String = (0..120).map(|n| format!("{}. item {n}\n", n + 3)).collect();
        let (blocks, seams) = split_long(parse(&source, RawHtml::Strip));
        let starts: Vec<Option<u64>> = blocks
            .iter()
            .map(|block| match block {
                Block::List { start, .. } => *start,
                other => panic!("expected a list, got {other:?}"),
            })
            .collect();
        assert_eq!(starts, [Some(3), Some(53), Some(103)]);
        assert!(seams[0].joins_next && seams[1].joins_previous && !seams[2].joins_next);
        let Block::List { items, .. } = &blocks[2] else {
            unreachable!()
        };
        assert_eq!(items.len(), 20);
        assert_eq!(text(&items[19], 0).text, "item 119");
    }

    #[test]
    fn a_long_table_is_split_with_its_head_only_on_top() {
        let mut source = "| a | b |\n|---|---|\n".to_string();
        for n in 0..75 {
            source.push_str(&format!("| {n} | x |\n"));
        }
        let (blocks, seams) = split_long(parse(&source, RawHtml::Strip));
        assert_eq!(blocks.len(), 2);
        let (
            Block::Table {
                head: first,
                rows: top,
            },
            Block::Table { head: second, rows },
        ) = (&blocks[0], &blocks[1])
        else {
            panic!("expected two tables")
        };
        assert_eq!(first.len(), 2);
        assert!(second.is_empty());
        assert_eq!(top.len() + rows.len(), 75);
        assert_eq!(rows[0][0].text, "50");
        assert!(seams[0].joins_next && seams[1].joins_previous);
    }
}

#[cfg(test)]
pub mod bench {
    use super::*;
    use gpui::{TestAppContext, TestDispatcher};
    use std::time::Instant;

    /// A README like a long changelog: about 400,000 characters in 12,600
    /// blocks.
    pub fn big_readme() -> String {
        let mut text = String::new();
        let mut n = 0;
        while text.len() < 399_000 {
            n += 1;
            match n % 4 {
                0 => text.push_str(&format!("## Release {n}\n\n")),
                1 => text.push_str(&format!("Fixed bug {n} in the **parser**.\n\n")),
                2 => text.push_str(&format!("- item {n}\n- see https://example.org/{n}\n\n")),
                _ => text.push_str(&format!("```\ncode line {n}\n```\n\n")),
            }
        }
        text
    }

    /// A plain-text README such as a `README.txt` or `README`: about
    /// 400,000 characters of lines, as `plain` reads it.
    pub fn big_plain_readme() -> String {
        let mut text = String::new();
        let mut n = 0;
        while text.len() < 399_000 {
            n += 1;
            text.push_str(&format!(
                "{n:>6}  Changed the way the parser reads line {n}; see section {}.\n",
                n % 97
            ));
        }
        text
    }

    struct Pane {
        document: Entity<Document>,
    }
    impl Render for Pane {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div()
                .id("pane")
                .size_full()
                .overflow_y_scroll()
                .child(render(&[Node::Document(self.document.clone())]))
        }
    }

    /// The README of the audit (#71) with real text shaping: parse, open
    /// and draw, redraw, then scroll through it a frame at a time.
    #[test]
    #[ignore = "benchmark: cargo test --release -- --ignored bench --nocapture"]
    fn bench_big_readme() {
        bench(&big_readme(), |source| parse(source, RawHtml::Strip));
    }

    /// The same for a 400,000-character plain-text README (#133), which is
    /// one code block split into parts.
    #[test]
    #[ignore = "benchmark: cargo test --release -- --ignored bench --nocapture"]
    fn bench_big_plain_readme() {
        bench(&big_plain_readme(), plain);
    }

    fn bench(source: &str, read: impl Fn(&str) -> Vec<Block>) {
        let text_system = gpui_platform::current_platform(true).text_system();
        let mut cx =
            TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text_system);
        let start = Instant::now();
        let blocks = read(source);
        let parsed = start.elapsed();

        let start = Instant::now();
        let (view, cx) = cx.add_window_view(|_, cx| Pane {
            document: cx.new(|_| Document::new(blocks)),
        });
        cx.run_until_parked();
        let first = start.elapsed();
        let count = view.read_with(cx, |pane, cx| pane.document.read(cx).blocks().len());

        let mut frames = Vec::new();
        for step in 0..40 {
            let start = Instant::now();
            if step < 2 {
                cx.update(|window, _| window.refresh());
            } else {
                cx.simulate_event(gpui::ScrollEvent {
                    position: gpui::point(px(200.), px(200.)),
                    delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.), px(-3000.))),
                    ..Default::default()
                });
            }
            cx.run_until_parked();
            frames.push(start.elapsed());
        }
        let drawn = view.read_with(cx, |pane, cx| pane.document.read(cx).drawn());
        let slowest = frames.iter().max().unwrap();
        println!(
            "chars {} blocks {count} parse {parsed:?} open+first frame {first:?} \
             redraws {:?} slowest of {} frames {slowest:?} drawn at the end {drawn:?}",
            source.len(),
            &frames[..2],
            frames.len(),
        );
        assert!(drawn.start > count / 10, "{drawn:?} of {count}");
        if !cfg!(debug_assertions) {
            assert!(first.as_millis() < 100 && slowest.as_millis() < 100);
        }
    }
}
