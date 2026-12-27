use std::{
    ops::Range,
    sync::OnceLock,
    sync::mpsc::{Receiver, Sender, channel},
    thread,
};

use eframe::egui::{Color32, Context, FontId, TextFormat, text::LayoutJob};
use ropey::Rope;
use tree_sitter::{InputEdit, Node, Parser, Query, QueryCursor, StreamingIterator, Tree};

struct Job {
    version: u64,
    rope: Rope,
    old_tree: Option<Tree>,
}

pub struct Highlighter {
    query: Query,
    colors: Vec<Option<Color32>>,
    tree: Option<Tree>,
    tree_version: u64,
    version: u64,
    pending: Vec<(u64, InputEdit)>,
    busy: bool,
    jobs: Sender<Job>,
    results: Receiver<(u64, Tree)>,
}

fn rules() -> (Query, Vec<Option<Color32>>) {
    let language = tree_sitter_cpp::LANGUAGE.into();
    // die c++-query baut auf der von c auf, alleine fehlt die hälfte
    let source = format!(
        "{}\n{}",
        tree_sitter_c::HIGHLIGHT_QUERY,
        tree_sitter_cpp::HIGHLIGHT_QUERY
    );
    let query = Query::new(&language, &source).expect("C++-Highlight-Query ist ungültig");
    let colors = query.capture_names().iter().map(|n| color(n)).collect();
    (query, colors)
}

/// Kurzer Code fertig eingefärbt, ohne Editor drumrum
pub fn colorize(code: &str, font: FontId) -> LayoutJob {
    static RULES: OnceLock<(Query, Vec<Option<Color32>>)> = OnceLock::new();
    let (query, colors) = RULES.get_or_init(rules);
    let plain = Color32::from_gray(212);
    let mut parser = Parser::new();
    let known = parser
        .set_language(&tree_sitter_cpp::LANGUAGE.into())
        .is_ok();
    let tree = known.then(|| parser.parse(code, None)).flatten();
    let colors = match &tree {
        Some(tree) => paint(
            tree,
            query,
            colors,
            &Rope::from_str(code),
            0..code.len(),
            plain,
        ),
        None => vec![plain; code.len()],
    };
    let mut job = LayoutJob::default();
    let mut start = 0;
    for (end, _) in code.char_indices().skip(1).chain([(code.len(), ' ')]) {
        if end == code.len() || colors[end] != colors[start] {
            let format = TextFormat::simple(font.clone(), colors[start]);
            job.append(&code[start..end], 0.0, format);
            start = end;
        }
    }
    job
}

impl Highlighter {
    pub fn new(ctx: Context) -> Self {
        let language = tree_sitter_cpp::LANGUAGE.into();
        let (query, colors) = rules();
        let (jobs, job_rx) = channel::<Job>();
        let (result_tx, results) = channel();
        thread::spawn(move || {
            let mut parser = Parser::new();
            parser
                .set_language(&language)
                .expect("C++-Grammatik passt nicht zur tree-sitter-Version");
            while let Ok(job) = job_rx.recv() {
                let tree = parser.parse_with_options(
                    &mut |byte, _| chunk_from(&job.rope, byte),
                    job.old_tree.as_ref(),
                    None,
                );
                let Some(tree) = tree else { continue };
                if result_tx.send((job.version, tree)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });

        Self {
            query,
            colors,
            tree: None,
            tree_version: 0,
            version: 1,
            pending: Vec::new(),
            busy: false,
            jobs,
            results,
        }
    }

    pub fn update(&mut self, rope: &Rope, edits: Vec<InputEdit>) {
        for edit in edits {
            self.version += 1;
            if let Some(tree) = &mut self.tree {
                tree.edit(&edit);
            }
            self.pending.push((self.version, edit));
        }
        while let Ok((version, mut tree)) = self.results.try_recv() {
            self.busy = false;
            // inzwischen getipptes nachziehen, sonst sind die farben verschoben
            self.pending.retain(|(v, _)| *v > version);
            for (_, edit) in &self.pending {
                tree.edit(edit);
            }
            self.tree = Some(tree);
            self.tree_version = version;
        }
        if !self.busy && self.tree_version != self.version {
            self.busy = self
                .jobs
                .send(Job {
                    version: self.version,
                    rope: rope.clone(),
                    old_tree: self.tree.clone(),
                })
                .is_ok();
        }
    }

    pub fn is_current(&self) -> bool {
        self.tree_version == self.version
    }

    /// Farbe pro Byte im angegebenen Bereich
    pub fn colors(&self, rope: &Rope, range: Range<usize>, default: Color32) -> Vec<Color32> {
        match &self.tree {
            Some(tree) => paint(tree, &self.query, &self.colors, rope, range, default),
            None => vec![default; range.len()],
        }
    }
}

fn paint(
    tree: &Tree,
    query: &Query,
    colors: &[Option<Color32>],
    rope: &Rope,
    range: Range<usize>,
    default: Color32,
) -> Vec<Color32> {
    let mut out = vec![default; range.len()];
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(range.clone());
    let text = |node: Node<'_>| {
        let len = rope.len_bytes();
        let end = node.end_byte().min(len);
        let start = node.start_byte().min(end);
        std::iter::once(match rope.get_byte_slice(start..end) {
            Some(slice) => slice.to_string(),
            None => String::new(),
        })
    };
    let mut found = Vec::new();
    let mut captures = cursor.captures(query, tree.root_node(), text);
    while let Some((m, index)) = captures.next() {
        let capture = m.captures()[*index];
        if let Some(color) = colors[capture.index as usize] {
            found.push((m.pattern_index, capture.node.byte_range(), color));
        }
    }
    // spätere patterns sind genauer und gewinnen
    found.sort_by_key(|(pattern, _, _)| *pattern);
    for (_, r, color) in found {
        let start = r.start.max(range.start);
        let end = r.end.min(range.end);
        if start < end {
            out[start - range.start..end - range.start].fill(color);
        }
    }
    out
}

fn chunk_from(rope: &Rope, byte: usize) -> &[u8] {
    if byte >= rope.len_bytes() {
        return &[];
    }
    let (chunk, start, _, _) = rope.chunk_at_byte(byte);
    &chunk.as_bytes()[byte - start..]
}

fn color(capture: &str) -> Option<Color32> {
    let (r, g, b) = match capture.split('.').next().unwrap_or_default() {
        "keyword" => (0xc5, 0x86, 0xc0),
        "function" => (0xdc, 0xdc, 0xaa),
        "type" => (0x4e, 0xc9, 0xb0),
        "string" => (0xce, 0x91, 0x78),
        "number" => (0xb5, 0xce, 0xa8),
        "constant" => (0x4f, 0xc1, 0xff),
        "comment" => (0x6a, 0x99, 0x55),
        "property" | "variable" => (0x9c, 0xdc, 0xfe),
        _ => return None,
    };
    Some(Color32::from_rgb(r, g, b))
}
