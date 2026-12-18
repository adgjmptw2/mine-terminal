//! The small markdown the side chat shows (mine's ui/chat-md.js): paragraphs, headings, fenced code, bullet and
//! numbered lists, `code`, **bold**, *italic* and http(s) links. Plain data only: the panel draws each piece as
//! text, so nothing in a model's answer is ever read as markup.

use std::ops::Range;
use std::rc::Rc;
use std::sync::LazyLock;

use gpui::{
    AnyElement, App, ElementId, FontStyle, FontWeight, HighlightStyle, InteractiveText, SharedString, StyledText, UnderlineStyle, Window,
    div, prelude::*, px, rgb,
};
use regex::Regex;

use crate::theme::c;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Inl {
    Text(String),
    Code(String),
    Bold(String),
    Italic(String),
    Link { text: String, href: String },
}

impl Inl {
    pub fn text(&self) -> &str {
        match self {
            Inl::Text(s) | Inl::Code(s) | Inl::Bold(s) | Inl::Italic(s) => s,
            Inl::Link { text, .. } => text,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Para(Vec<Inl>),
    Head(Vec<Inl>),
    Code { lang: String, text: String },
    Ul(Vec<Vec<Inl>>),
    Ol(Vec<Vec<Inl>>),
}

static INLINE: LazyLock<Regex> = LazyLock::new(|| {
    // Links keep a pair of brackets inside them (Wikipedia's "Rust_(programming_language)"); a bare link's last
    // character is no sentence's full stop or comma.
    Regex::new(r#"`([^`\n]+)`|\*\*([^*\n]+)\*\*|\*([^*\n]+)\*|\[([^\]\n]+)\]\((https?://(?:[^\s()]|\([^\s()]*\))+)\)|(https?://(?:[^\s<>()]|\([^\s<>()]*\))*(?:[^\s<>().,;:!?'"]|\([^\s<>()]*\)))"#)
        .unwrap()
});
/// A code fence: three or more backticks or tildes, then its info (a language, maybe more: "rust,no_run", "c#",
/// `ts title="a.ts"`; no backtick in a backtick fence's info).
static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(`{3,}|~{3,})\s*([^`]*?)\s*$").unwrap());
static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s{0,3}#{1,6}\s+(.*)$").unwrap());
static ITEM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*([-*+]|[0-9]{1,3}[.)])\s+(.*)$").unwrap());

/// Inline pieces of one line or paragraph.
pub fn inline(src: &str) -> Vec<Inl> {
    let mut out = Vec::new();
    let mut last = 0;
    for m in INLINE.captures_iter(src) {
        let all = m.get(0).unwrap();
        if all.start() > last {
            out.push(Inl::Text(src[last..all.start()].to_string()));
        }
        let g = |i: usize| m.get(i).map(|x| x.as_str().to_string());
        out.push(if let Some(s) = g(1) {
            Inl::Code(s)
        } else if let Some(s) = g(2) {
            Inl::Bold(s)
        } else if let Some(s) = g(3) {
            Inl::Italic(s)
        } else if let (Some(text), Some(href)) = (g(4), g(5)) {
            Inl::Link { text, href }
        } else {
            let s = all.as_str().to_string();
            Inl::Link { text: s.clone(), href: s }
        });
        last = all.end();
    }
    if last < src.len() {
        out.push(Inl::Text(src[last..].to_string()));
    }
    out
}

/// Blocks. An unclosed fence (an answer still streaming) is code to the end.
pub fn parse(text: &str) -> Vec<Block> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = text.split('\n').collect();
    let mut blocks: Vec<Block> = Vec::new();
    // Whether the last list block still takes items (a blank line closes it).
    let mut open = false;
    let mut para: Vec<&str> = Vec::new();
    let flush = |para: &mut Vec<&str>, blocks: &mut Vec<Block>| {
        if !para.is_empty() {
            blocks.push(Block::Para(inline(&para.join("\n"))));
            para.clear();
        }
    };
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        if let Some(f) = FENCE.captures(line) {
            flush(&mut para, &mut blocks);
            open = false;
            let mark = f.get(1).unwrap().as_str();
            // Closed by a line of the same character, at least as long (a ``` inside a ```` block is its text).
            let closes = |l: &str| {
                let t = l.trim();
                t.len() >= mark.len() && t.chars().all(|c| mark.starts_with(c))
            };
            let mut code = Vec::new();
            i += 1;
            while i < lines.len() && !closes(lines[i]) {
                code.push(lines[i]);
                i += 1;
            }
            // The language is the info's first word ("rust,no_run" → rust).
            let info = f.get(2).map_or("", |m| m.as_str());
            let lang = info.split(|c: char| c.is_whitespace() || c == ',' || c == '{').next().unwrap_or("");
            blocks.push(Block::Code { lang: lang.to_string(), text: code.join("\n") });
            i += 1;
            continue;
        }
        if let Some(h) = HEAD.captures(line) {
            flush(&mut para, &mut blocks);
            open = false;
            blocks.push(Block::Head(inline(h.get(1).unwrap().as_str())));
            i += 1;
            continue;
        }
        if let Some(li) = ITEM.captures(line) {
            flush(&mut para, &mut blocks);
            let numbered = li.get(1).unwrap().as_str().as_bytes()[0].is_ascii_digit();
            let item = inline(li.get(2).unwrap().as_str());
            match blocks.last_mut() {
                Some(Block::Ol(items)) if open && numbered => items.push(item),
                Some(Block::Ul(items)) if open && !numbered => items.push(item),
                _ => blocks.push(if numbered { Block::Ol(vec![item]) } else { Block::Ul(vec![item]) }),
            }
            open = true;
            i += 1;
            continue;
        }
        if line.trim().is_empty() {
            flush(&mut para, &mut blocks);
            open = false;
            i += 1;
            continue;
        }
        para.push(line);
        i += 1;
    }
    flush(&mut para, &mut blocks);
    blocks
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Code,
    Bold,
    Italic,
    Link,
}

/// One block's inline pieces as one string with styled ranges (drawn as one wrapped text).
#[derive(Clone, Debug)]
pub struct Flat {
    text: SharedString,
    marks: Vec<(Range<usize>, Mark)>,
    links: Vec<(Range<usize>, String)>,
}

fn flat(parts: &[Inl]) -> Flat {
    let mut text = String::new();
    let (mut marks, mut links) = (Vec::new(), Vec::new());
    for p in parts {
        let start = text.len();
        text.push_str(p.text());
        let r = start..text.len();
        let mark = match p {
            Inl::Text(_) => None,
            Inl::Code(_) => Some(Mark::Code),
            Inl::Bold(_) => Some(Mark::Bold),
            Inl::Italic(_) => Some(Mark::Italic),
            Inl::Link { href, .. } => {
                links.push((r.clone(), href.clone()));
                Some(Mark::Link)
            }
        };
        if let Some(m) = mark
            && !r.is_empty()
        {
            marks.push((r, m));
        }
    }
    Flat { text: text.into(), marks, links }
}

/// What a bubble draws: its blocks, each flattened once (a streaming answer is parsed again only while it grows).
#[derive(Clone, Debug)]
pub enum Shown {
    Para(Flat),
    Head(Flat),
    Code(SharedString),
    List { ordered: bool, items: Vec<Flat> },
}

pub struct Doc {
    pub blocks: Vec<Shown>,
}

impl Doc {
    /// The words of every block, one block a line (tests).
    pub fn plain(&self) -> String {
        let mut out = Vec::new();
        for b in &self.blocks {
            match b {
                Shown::Para(f) | Shown::Head(f) => out.push(f.text.to_string()),
                Shown::Code(t) => out.push(t.to_string()),
                Shown::List { items, .. } => out.extend(items.iter().map(|f| f.text.to_string())),
            }
        }
        out.join("\n")
    }

    pub fn new(text: &str) -> Doc {
        let blocks = parse(text)
            .into_iter()
            .map(|b| match b {
                Block::Para(i) => Shown::Para(flat(&i)),
                Block::Head(i) => Shown::Head(flat(&i)),
                Block::Code { text, .. } => Shown::Code(text.into()),
                Block::Ul(items) => Shown::List { ordered: false, items: items.iter().map(|i| flat(i)).collect() },
                Block::Ol(items) => Shown::List { ordered: true, items: items.iter().map(|i| flat(i)).collect() },
            })
            .collect();
        Doc { blocks }
    }
}

/// Opens a link (the panel checks it is http(s) and hands it to the browser).
pub type OnLink = Rc<dyn Fn(&str, &mut Window, &mut App)>;

fn styled(f: &Flat, id: ElementId, mono: &SharedString, on_link: &OnLink) -> AnyElement {
    let accent = rgb(c().accent).into();
    let highlights = f.marks.iter().map(|(r, m)| {
        let h = match m {
            Mark::Code => HighlightStyle { background_color: Some(c().ink(0.08)), ..Default::default() },
            Mark::Bold => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() },
            Mark::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
            Mark::Link => HighlightStyle {
                color: Some(accent),
                underline: Some(UnderlineStyle { color: Some(accent), thickness: px(1.), wavy: false }),
                ..Default::default()
            },
        };
        (r.clone(), h)
    });
    let code: Vec<(Range<usize>, SharedString)> = f.marks.iter().filter(|(_, m)| *m == Mark::Code).map(|(r, _)| (r.clone(), mono.clone())).collect();
    let text = StyledText::new(f.text.clone()).with_highlights(highlights.collect::<Vec<_>>()).with_font_family_overrides(code);
    if f.links.is_empty() {
        return text.into_any_element();
    }
    let ranges: Vec<Range<usize>> = f.links.iter().map(|(r, _)| r.clone()).collect();
    let hrefs: Vec<String> = f.links.iter().map(|(_, h)| h.clone()).collect();
    // A link's address under a resting pointer (mine's title on its links).
    let tips: Vec<(Range<usize>, SharedString)> = f.links.iter().map(|(r, h)| (r.clone(), h.clone().into())).collect();
    let on_link = on_link.clone();
    InteractiveText::new(id, text)
        .on_click(ranges, move |i, window, cx| on_link(&hrefs[i], window, cx))
        .tooltip(move |i, _, cx| tips.iter().find(|(r, _)| r.contains(&i)).map(|(_, h)| cx.new(|_| crate::workspace::Hint(h.clone())).into()))
        .into_any_element()
}

/// The blocks drawn (mine's `.md`: 6px between blocks, lists indented, code on the terminal's colours).
pub fn render(doc: &Doc, id: &str, mono: &SharedString, on_link: &OnLink) -> AnyElement {
    let p = c();
    let eid = |b: usize, i: usize| ElementId::Name(format!("{id}-{b}-{i}").into());
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .min_w_0()
        .children(doc.blocks.iter().enumerate().map(|(b, s)| match s {
            Shown::Para(f) => div().child(styled(f, eid(b, 0), mono, on_link)).into_any_element(),
            Shown::Head(f) => div().text_size(px(13.5)).font_weight(FontWeight::BOLD).child(styled(f, eid(b, 0), mono, on_link)).into_any_element(),
            Shown::Code(t) => div()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(8.))
                .bg(rgb(p.term_bg))
                .text_color(rgb(p.tile_fg))
                .font_family(mono.clone())
                .text_size(px(12.5))
                .child(t.clone())
                .into_any_element(),
            Shown::List { ordered, items } => div()
                .flex()
                .flex_col()
                .children(items.iter().enumerate().map(|(i, f)| {
                    let mark = if *ordered { format!("{}.", i + 1) } else { "•".into() };
                    div()
                        .flex()
                        .child(div().flex_none().w(px(18.)).child(mark))
                        .child(div().flex_1().min_w_0().child(styled(f, eid(b, i), mono, on_link)))
                }))
                .into_any_element(),
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(b: &[Block]) -> Vec<&'static str> {
        b.iter()
            .map(|x| match x {
                Block::Para(_) => "p",
                Block::Head(_) => "h",
                Block::Code { .. } => "code",
                Block::Ul(_) => "ul",
                Block::Ol(_) => "ol",
            })
            .collect()
    }

    #[test]
    fn blocks_and_inline_nothing_read_as_html() {
        let b = parse("# Title\n\nSome **bold** and `code` <b>x</b>\n\n- one\n- two\n\n1. a\n2. b\n\n```js\nlet x = '<img src=x>';\n```\nafter");
        assert_eq!(kinds(&b), ["h", "p", "ul", "ol", "code", "p"]);
        assert_eq!(b[4], Block::Code { lang: "js".into(), text: "let x = '<img src=x>';".into() });
        let Block::Para(p) = &b[1] else { panic!() };
        assert!(matches!(p.as_slice(), [Inl::Text(_), Inl::Bold(_), Inl::Text(_), Inl::Code(_), Inl::Text(_)]));
        assert_eq!(p[4], Inl::Text(" <b>x</b>".into()), "tags stay text");
        assert_eq!(
            inline("see [docs](https://a.b/c) or https://x.y/z."),
            [
                Inl::Text("see ".into()),
                Inl::Link { text: "docs".into(), href: "https://a.b/c".into() },
                Inl::Text(" or ".into()),
                Inl::Link { text: "https://x.y/z".into(), href: "https://x.y/z".into() },
                Inl::Text(".".into()),
            ]
        );
        assert!(inline("[x](javascript:alert(1))").iter().all(|x| matches!(x, Inl::Text(_))), "only http(s) links");
        assert_eq!(kinds(&parse("```\nstill streaming")), ["code"]);
    }

    #[test]
    fn flattened_with_marks_and_links() {
        let f = flat(&inline("a **b** `c` [d](https://e.f) *g*"));
        assert_eq!(f.text.as_ref(), "a b c d g");
        assert_eq!(f.marks.iter().map(|(r, m)| (&f.text[r.clone()], *m)).collect::<Vec<_>>(), [("b", Mark::Bold), ("c", Mark::Code), ("d", Mark::Link), ("g", Mark::Italic)]);
        assert_eq!(f.links, [(6..7, "https://e.f".to_string())]);
    }

    #[test]
    fn lists_join_until_a_blank_line() {
        assert_eq!(kinds(&parse("- a\n- b\n\n- c")), ["ul", "ul"]);
        assert_eq!(kinds(&parse("- a\n1. b")), ["ul", "ol"]);
        let b = parse("1) x\n2) y");
        assert_eq!(b, [Block::Ol(vec![vec![Inl::Text("x".into())], vec![Inl::Text("y".into())]])]);
        assert_eq!(kinds(&parse("~~~\ncode\n~~~\n  ```\n")), ["code", "code"]);
        assert_eq!(parse("a\r\nb"), [Block::Para(vec![Inl::Text("a\nb".into())])]);
    }

    #[test]
    fn fences_with_info_and_longer_fences_and_links_with_brackets() {
        let b = parse("```c#\nvar x = 1;\n```\nafter");
        assert_eq!(kinds(&b), ["code", "p"]);
        assert!(matches!(&b[0], Block::Code { lang, text } if lang == "c#" && text == "var x = 1;"));
        assert!(matches!(&parse("```rust,no_run\nfn a() {}\n```")[0], Block::Code { lang, .. } if lang == "rust"));
        assert_eq!(kinds(&parse("````markdown\n```\n````\nNormal text")), ["code", "p"]);
        // Indented (under a list item): still a fence.
        assert_eq!(kinds(&parse("1. Run:\n\n    ```sh\n    echo hi\n    ```\nafter")), ["ol", "code", "p"]);
        let wiki = "https://en.wikipedia.org/wiki/Rust_(programming_language)";
        assert_eq!(inline(&format!("[Rust]({wiki})")), [Inl::Link { text: "Rust".into(), href: wiki.into() }]);
        assert_eq!(inline(&format!("see {wiki}.")), [Inl::Text("see ".into()), Inl::Link { text: wiki.into(), href: wiki.into() }, Inl::Text(".".into())]);
        assert_eq!(inline("(https://a.b/c)"), [Inl::Text("(".into()), Inl::Link { text: "https://a.b/c".into(), href: "https://a.b/c".into() }, Inl::Text(")".into())]);
    }

    /// A long streamed answer (40 KB): what one more piece of it costs to read again.
    #[test]
    #[ignore]
    fn cost_of_reading_a_long_answer_again() {
        let mut text = String::new();
        while text.len() < 40_000 {
            text.push_str("Some **bold** words and `code` with a [link](https://a.b/c) here.\n- item one\n- item two\n\n```rust\nfn a() {}\n```\n");
        }
        let t0 = std::time::Instant::now();
        for _ in 0..10 {
            std::hint::black_box(Doc::new(&text));
        }
        eprintln!("40 KB answer: {:?} per read", t0.elapsed() / 10);
    }
}
