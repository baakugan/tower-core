//! The Wiki's prose layer (ADR 0014 §1.3, §3, §3a): authored Markdown read at RUNTIME from the app's doc dir
//! (`<prefix>_DOC`, default `~/<App::doc_home>`), so a doc edit shows without a deploy. A host
//! without the docs gets [`Docs::empty`] — facts only, never an error.
//!
//! Address convention (where the prose of a key lives):
//! - `module:<id>` → the lead of `modules/<id>.md` (text before its first `##`, else its first `##` section).
//! - any key → a marker line `<!-- wiki:<key> -->` in any doc file (modules/, platform/, the app's own folder, decisions/):
//!   the marker owns the heading right below it (its whole section, sub-headings included) — or, without a
//!   heading, the text up to the next heading. Markers are invisible in Obsidian/GitHub; renaming a heading
//!   cannot break them. Several markers may stand on consecutive lines.
//! - `adr:<nnnn>` → `decisions/<nnnn>-*.md` and `decisions/archive/<nnnn>-*.md` (whole file).
//! - `term:<slug>` → one row of `glossary.md` (slug of the bold term, see [`slug`]).
//! - `guide:<slug>` → `guides/<nn>-<slug>.md` (frontmatter `title:`, `verified:`, optional `group:`), ordered by `<nn>`.
//!   Extra guide directories (app hook, learning guides) use the same format and join the same `guides` list.
//!
//! Guide markup (rendered by [`render`]): `[[wiki:<key>]]` / `[[wiki:<key>|Text]]` = inline slot to a page,
//! `[[open:<app address>]]` = „Ausprobieren“ button (opened through `openIn()`), `> [!tip]` = tip box (GFM
//! alert). Raw HTML in a doc renders as text (CSP: no inline script, no injected markup); only `http(s):` /
//! `mailto:` links survive, doc-relative links become plain text.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd, html};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One decision record.
#[derive(Clone, Debug)]
pub struct Adr {
    pub num: String,
    pub title: String,
    pub status: String,
    pub file: String,
    pub archived: bool,
    pub md: String,
}

/// One glossary row.
#[derive(Clone, Debug)]
pub struct Term {
    pub slug: String,
    pub name: String,
    pub group: String,
    pub md: String,
}

/// One guide (Anleitung).
#[derive(Clone, Debug)]
pub struct Guide {
    pub slug: String,
    pub n: u32,
    pub title: String,
    pub verified: String,
    pub group: String,
    pub file: String,
    pub md: String,
}

/// One `[[wiki:…]]` / `[[open:…]]` link in a guide.
#[derive(Clone, Debug, PartialEq)]
pub struct GuideLink {
    pub guide: String,
    pub step: String,
    pub kind: &'static str,
    pub target: String,
}

/// Everything the wiki reads from the app's doc dir, loaded once per request (small: a few dozen files).
#[derive(Clone, Debug, Default)]
pub struct Docs {
    pub root: Option<PathBuf>,
    pub adrs: Vec<Adr>,
    pub terms: Vec<Term>,
    pub guides: Vec<Guide>,
    /// key → [(file, markdown)] from `<!-- wiki:<key> -->` markers and module leads.
    pub prose: HashMap<String, Vec<(String, String)>>,
    /// Module id → the raw lead of `modules/<id>.md` (plain-md, not marked prose). A doc file `mod-<id>.md`
    /// is also stored under the bare `<id>`, so a lead lookup by module id hits either naming.
    pub module_leads: HashMap<String, String>,
}

/// `<prefix>_DOC` (e.g. `APP_DOC`), else `$HOME/<App::doc_home>` (see [`crate::app`]).
pub fn default_root() -> PathBuf {
    if let Some(p) = crate::app::var_os("DOC") {
        return PathBuf::from(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    home.join(crate::app::get().doc_home)
}

/// URL-ish slug: lower case, umlauts folded (ä→ae …), every other non-alphanumeric run → `-`.
pub fn slug(s: &str) -> String {
    let mut out = String::new();
    for ch in s.to_lowercase().chars() {
        match ch {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            c if c.is_ascii_alphanumeric() => out.push(c),
            _ => {
                if !out.ends_with('-') {
                    out.push('-');
                }
            }
        }
    }
    out.trim_matches('-').to_string()
}

fn heading_level(line: &str) -> Option<usize> {
    let n = line.chars().take_while(|c| *c == '#').count();
    (n > 0 && n <= 6 && line[n..].starts_with(' ')).then_some(n)
}

fn marker_keys(line: &str) -> Option<Vec<String>> {
    let t = line.trim();
    let inner = t.strip_prefix("<!--")?.strip_suffix("-->")?.trim();
    let rest = inner.strip_prefix("wiki:")?;
    Some(rest.split_whitespace().map(|k| k.trim_start_matches("wiki:").to_string()).filter(|k| !k.is_empty()).collect())
}

/// Lines of one marked section: the heading right below the markers and everything up to the next heading of
/// the same or a higher level (the heading line itself is kept — it names the section).
fn marked_sections(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = vec![];
    let mut i = 0;
    while i < lines.len() {
        let Some(mut keys) = marker_keys(lines[i]) else {
            i += 1;
            continue;
        };
        let mut j = i + 1;
        while j < lines.len() {
            if let Some(k) = marker_keys(lines[j]) {
                keys.extend(k);
                j += 1;
            } else if lines[j].trim().is_empty() {
                j += 1;
            } else {
                break;
            }
        }
        let start = j;
        let lvl = lines.get(j).and_then(|l| heading_level(l));
        let mut end = start + usize::from(lvl.is_some());
        while end < lines.len() {
            let l = lines[end];
            if marker_keys(l).is_some() {
                break;
            }
            match (heading_level(l), lvl) {
                (Some(h), Some(lv)) if h <= lv => break,
                (Some(_), None) => break,
                _ => {}
            }
            end += 1;
        }
        let body = lines[start..end].join("\n").trim().to_string();
        for k in keys {
            out.push((k, body.clone()));
        }
        i = end.max(i + 1);
    }
    out
}

/// Text after the H1 up to the first `##`; if that is empty, the first `##` section (without its heading).
fn module_lead(text: &str) -> String {
    // a marker ends the lead: what follows it belongs to the marked key
    let lines: Vec<&str> = text.lines().map(|l| if marker_keys(l).is_some() { "## ·" } else { l }).collect();
    let after_h1 = lines.iter().position(|l| heading_level(l) == Some(1)).map(|p| p + 1).unwrap_or(0);
    let rest = &lines[after_h1..];
    let first_h2 = rest.iter().position(|l| heading_level(l).is_some_and(|n| n <= 2)).unwrap_or(rest.len());
    let lead = rest[..first_h2].join("\n").trim().to_string();
    if !lead.is_empty() || first_h2 >= rest.len() {
        return lead;
    }
    let sec = &rest[first_h2 + 1..];
    let end = sec.iter().position(|l| heading_level(l).is_some()).unwrap_or(sec.len());
    sec[..end].join("\n").trim().to_string()
}

/// The nav hover card (ADR 0020 §3d): the lead markdown as one plain-sentence excerpt — wiki markers,
/// comments and `<sub>` boilerplate dropped, images gone, links and wiki-slots reduced to their text,
/// emphasis and code ticks stripped (pulldown renders the lead to plain text); the first complete
/// sentence (dates, versions and one-letter abbreviations never end it), else at most `max` characters
/// cut at a word. No markdown survives: the tooltip renderer is plain text.
pub fn lead_excerpt(md: &str, max: usize) -> String {
    let md = rewrite(md, &|_kind, t, label| {
        label.map(str::to_string).unwrap_or_else(|| if _kind == "wiki" { t.to_string() } else { String::new() })
    });
    let mut s = String::new();
    let (mut image, mut html_block, mut meta_span) = (0usize, 0usize, false);
    for e in Parser::new(&md) {
        match e {
            Event::Start(Tag::Image { .. }) => image += 1,
            Event::End(TagEnd::Image) => image = image.saturating_sub(1),
            Event::Start(Tag::HtmlBlock) => html_block += 1,
            Event::End(TagEnd::HtmlBlock) => html_block = html_block.saturating_sub(1),
            Event::Html(h) | Event::InlineHtml(h) => {
                // boilerplate spans (<sub> since-lines, comments) leave no text; <br> is a word break
                let tag: String = h.trim().trim_start_matches(['<', '/']).chars()
                    .take_while(char::is_ascii_alphabetic).collect::<String>().to_lowercase();
                if matches!(tag.as_str(), "sub" | "sup" | "small" | "kbd") {
                    meta_span = !h.trim_start().starts_with("</");
                }
            }
            Event::Text(t) | Event::Code(t) if image == 0 && html_block == 0 && !meta_span => s.push_str(&t),
            Event::SoftBreak | Event::HardBreak | Event::End(TagEnd::Paragraph) => s.push(' '),
            Event::End(TagEnd::Heading(_)) => break,
            _ => {}
        }
        if s.len() > max * 4 {
            break;
        }
    }
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = s.chars().collect();
    let mut end = 0;   // end of the first sentence (index into chars)
    let mut i = 0;
    while i < chars.len() {
        // a sentence ends at a dot after a word when the next word starts capitalised or the text ends:
        // never after a digit (versions), never a one-letter abbreviation ("z. B."), never a file name
        // ("tower-queue.md am" — the word after the dot is lower case)
        if chars[i] == '.'
            && i > 1 && chars[i - 1].is_alphabetic() && chars[i - 2].is_alphanumeric()
            && match chars.get(i + 1) {
                None => true,
                Some(&c) if c.is_whitespace() => chars.get(i + 2).is_none_or(|n| n.is_uppercase()),
                _ => false,
            }
        {
            end = i + 1;
            break;
        }
        i += 1;
    }
    if end == 0 || end > max {   // no sentence inside the budget: cut at a word, never mid-path
        let hard = max.min(chars.len());
        let mut cut = hard;
        if hard < chars.len() {
            while cut > 0 && !chars[cut - 1].is_whitespace() {
                cut -= 1;
            }
            if cut == 0 {
                cut = hard;
            }
        }
        let mut out: String = chars[..cut].iter().collect();
        if hard < chars.len() {
            out = out.trim_end().to_string();
            out.push('…');
        }
        return out;
    }
    chars[..end].iter().collect()
}

fn strip_frontmatter(text: &str) -> (HashMap<String, String>, String) {
    let mut fm = HashMap::new();
    if let Some(rest) = text.strip_prefix("---\n")
        && let Some(end) = rest.find("\n---")
    {
        for l in rest[..end].lines() {
            if let Some((k, v)) = l.split_once(':') {
                fm.insert(k.trim().to_string(), v.trim().trim_matches('"').to_string());
            }
        }
        let body = rest[end + 4..].trim_start_matches(|c| c != '\n').trim_start_matches('\n');
        return (fm, body.to_string());
    }
    (fm, text.to_string())
}

fn md_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut items: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    items.sort();
    for p in items {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with('.') || name == "templates" || name == "guides" {
            continue;
        }
        if p.is_dir() && depth > 0 {
            md_files(&p, depth - 1, out);
        } else if name.ends_with(".md") {
            out.push(p);
        }
    }
}

fn load_guides_dir(dir: &Path, lang: crate::wiki_i18n::Lang, file_of: &dyn Fn(&Path) -> String) -> Vec<Guide> {
    let mut paths: Vec<PathBuf> = vec![];
    if lang == crate::wiki_i18n::Lang::De
        && let Ok(rd) = std::fs::read_dir(dir.join("de"))
    {
        paths.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_file()));
    }
    if let Ok(rd) = std::fs::read_dir(dir) {
        for p in rd.flatten().map(|e| e.path()).filter(|p| p.is_file()) {
            if !paths.iter().any(|q| q.file_name() == p.file_name()) {
                paths.push(p);
            }
        }
    }
    let mut g = vec![];
    for p in paths {
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
        let Some(stem) = name.strip_suffix(".md") else { continue };
        let Some((nn, s)) = stem.split_once('-') else { continue };
        let Ok(n) = nn.parse::<u32>() else { continue };
        let Ok(text) = std::fs::read_to_string(&p) else { continue };
        let (fm, body) = strip_frontmatter(&text);
        let mut title = fm.get("title").cloned().unwrap_or_default();
        let mut lines: Vec<&str> = body.lines().collect();
        if let Some(pos) = lines.iter().position(|l| heading_level(l) == Some(1)) {
            if title.is_empty() {
                title = lines[pos].trim_start_matches('#').trim().to_string();
            }
            lines.remove(pos);
        }
        if title.is_empty() {
            title = s.to_string();
        }
        g.push(Guide {
            slug: s.to_string(),
            n,
            title,
            verified: fm.get("verified").cloned().unwrap_or_default(),
            group: fm.get("group").cloned().unwrap_or_default(),
            file: file_of(&p),
            md: lines.join("\n").trim().to_string(),
        });
    }
    g.sort_by_key(|x| x.n);
    g
}

impl Docs {
    pub fn empty() -> Docs {
        Docs::default()
    }

    /// Read every doc file under `root`. A missing root = [`Docs::empty`]; unreadable files are skipped.
    pub fn load(root: &Path) -> Docs {
        Docs::load_lang(root, crate::wiki_i18n::Lang::En)
    }

    /// Like [`Docs::load`]; guides in `lang`: `en` → `guides/`, `de` → `guides/de/`, each German guide missing
    /// there falls back to the English one in `guides/` (same `<nn>-<slug>.md` file name = same key).
    pub fn load_lang(root: &Path, lang: crate::wiki_i18n::Lang) -> Docs {
        if !root.is_dir() {
            return Docs::empty();
        }
        let rel = |p: &Path| p.strip_prefix(root).unwrap_or(p).to_string_lossy().to_string();
        let mut d = Docs { root: Some(root.to_path_buf()), ..Docs::default() };
        let mut files = vec![];
        md_files(root, 3, &mut files);
        for p in &files {
            let Ok(text) = std::fs::read_to_string(p) else { continue };
            let r = rel(p);
            for (k, md) in marked_sections(&text) {
                d.prose.entry(k).or_default().push((r.clone(), md));
            }
            // module lead
            if let Some(id) = r.strip_prefix("modules/").and_then(|x| x.strip_suffix(".md"))
                && !id.contains('/')
                && id != "README"
            {
                let lead = module_lead(&text);
                if !lead.is_empty() {
                    d.prose.entry(format!("module:{id}")).or_default().insert(0, (r.clone(), lead.clone()));
                    let key = id.trim_start_matches("mod-").to_string();
                    d.module_leads.insert(key, lead);
                }
            }
            // decisions
            if let Some(f) = r.strip_prefix("decisions/") {
                let archived = f.starts_with("archive/");
                let name = f.trim_start_matches("archive/");
                if name.len() > 5 && name[..4].chars().all(|c| c.is_ascii_digit()) && name.as_bytes()[4] == b'-' {
                    let num = name[..4].to_string();
                    let mut title = String::new();
                    let mut status = String::new();
                    let mut body = vec![];
                    for l in text.lines() {
                        if title.is_empty() && heading_level(l) == Some(1) {
                            let h = l.trim_start_matches('#').trim();
                            title = h.split_once(" — ").map(|x| x.1).unwrap_or(h).to_string();
                            continue;
                        }
                        if status.is_empty() && l.starts_with("Status:") {
                            status = l["Status:".len()..].trim().to_string();
                            continue;
                        }
                        body.push(l);
                    }
                    d.adrs.push(Adr { num, title, status, file: r.clone(), archived, md: body.join("\n").trim().to_string() });
                }
            }
            if r == "glossary.md" {
                d.terms = parse_glossary(&text);
            }
        }
        d.adrs.sort_by(|a, b| a.num.cmp(&b.num));
        // guides
        d.guides = load_guides_dir(&root.join("guides"), lang, &rel);
        d
    }

    /// Add guides from another directory (same `NN-slug.md` format, frontmatter `title`, `verified`, `group`);
    /// German `de/` files override files of the same name. They lead the guide index; slugs already present in
    /// the docs are skipped.
    pub fn extend_guides(&mut self, dir: &Path, lang: crate::wiki_i18n::Lang) {
        let extra = load_guides_dir(dir, lang, &|p| p.to_string_lossy().to_string());
        let mut lead: Vec<Guide> = vec![];
        for g in extra {
            if !self.guides.iter().any(|x| x.slug == g.slug) && !lead.iter().any(|x| x.slug == g.slug) {
                lead.push(g);
            }
        }
        lead.append(&mut self.guides);
        self.guides = lead;
    }

    pub fn adr(&self, num: &str) -> Option<&Adr> {
        self.adrs.iter().find(|a| a.num == num)
    }
    pub fn term(&self, slug: &str) -> Option<&Term> {
        self.terms.iter().find(|t| t.slug == slug)
    }
    pub fn guide(&self, slug: &str) -> Option<&Guide> {
        self.guides.iter().find(|g| g.slug == slug)
    }

    /// Authored prose of a key: `[(source file, markdown)]` (empty = no prose).
    pub fn prose_of(&self, key: &str) -> Vec<(String, String)> {
        self.prose.get(key).cloned().unwrap_or_default()
    }

    /// Every `[[wiki:…]]` / `[[open:…]]` of every guide, with the step (`##` heading) it stands in.
    pub fn guide_links(&self) -> Vec<GuideLink> {
        let mut out = vec![];
        for g in &self.guides {
            let mut step = g.title.clone();
            for l in g.md.lines() {
                if let Some(n) = heading_level(l)
                    && n <= 3
                {
                    step = l.trim_start_matches('#').trim().to_string();
                }
                for (kind, target, _) in links_in(l) {
                    out.push(GuideLink { guide: g.slug.clone(), step: step.clone(), kind, target });
                }
            }
        }
        out
    }
}

fn parse_glossary(text: &str) -> Vec<Term> {
    let mut out: Vec<Term> = vec![];
    let mut group = String::new();
    for l in text.lines() {
        if heading_level(l) == Some(2) {
            group = l.trim_start_matches('#').trim().to_string();
            continue;
        }
        let Some(row) = l.strip_prefix("| **") else { continue };
        let Some((name, rest)) = row.split_once("**") else { continue };
        let Some((_, meaning)) = rest.split_once('|') else { continue };
        let meaning = meaning.trim().trim_end_matches('|').trim();
        let name = name.trim().to_string();
        let mut s = slug(&name.replace('`', ""));
        if s.is_empty() {
            continue;
        }
        if out.iter().any(|t| t.slug == s) {
            s = format!("{s}-{}", slug(&group));
        }
        out.push(Term { slug: s, name, group: group.clone(), md: meaning.to_string() });
    }
    out
}

/// Byte offsets of `[[` that stand outside code (inline `` `…` `` spans and ``` fenced blocks): markup shown as
/// an example inside code is text, not a link.
fn open_brackets(s: &str) -> Vec<usize> {
    let b = s.as_bytes();
    let mut out = vec![];
    let (mut i, mut fence, mut tick) = (0usize, false, 0usize);
    let mut line_start = true;
    while i < b.len() {
        if line_start && s[i..].trim_start_matches(' ').starts_with("```") {
            fence = !fence;
            // the fence line itself (``` + info string) is never a link and never an inline code span
            i = s[i..].find('\n').map(|n| i + n).unwrap_or(b.len());
            continue;
        }
        line_start = b[i] == b'\n';
        if fence {
            i += 1;
            continue;
        }
        if b[i] == b'`' {
            let mut n = 0;
            while i + n < b.len() && b[i + n] == b'`' {
                n += 1;
            }
            if tick == 0 {
                tick = n;
            } else if tick == n {
                tick = 0;
            }
            i += n;
            continue;
        }
        if tick == 0 && b[i] == b'[' && b.get(i + 1) == Some(&b'[') {
            out.push(i);
            i += 2;
            continue;
        }
        i += 1;
    }
    out
}

/// `[[wiki:<key>]]`, `[[wiki:<key>|Text]]`, `[[open:<address>]]` in one string: `(kind, target, label)`.
pub fn links_in(s: &str) -> Vec<(&'static str, String, Option<String>)> {
    let mut out = vec![];
    let mut skip_to = 0;
    for p in open_brackets(s) {
        if p < skip_to {
            continue;
        }
        let after = &s[p + 2..];
        let Some(end) = after.find("]]") else { break };
        skip_to = p + 2 + end + 2;
        let inner = &after[..end];
        let (kind, body) = if let Some(b) = inner.strip_prefix("wiki:") {
            ("wiki", b)
        } else if let Some(b) = inner.strip_prefix("open:") {
            ("open", b)
        } else {
            continue;
        };
        let (t, label) = match body.split_once('|') {
            Some((t, l)) => (t.trim().to_string(), Some(l.trim().to_string())),
            None => (body.trim().to_string(), None),
        };
        out.push((kind, t, label));
    }
    out
}

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

fn md_esc(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        if "\\`*_[]<>#|".contains(c) {
            o.push('\\');
        }
        o.push(c);
    }
    o
}

/// Rewrite the guide markup into ordinary Markdown links with private schemes (`zwwiki:` / `zwopen:`) that
/// [`render`] turns into slots/buttons. `name_of(key)` = `(icon, name)` from the wiki index.
fn pre(md: &str, name_of: &dyn Fn(&str) -> Option<(String, String)>, lang: crate::wiki_i18n::Lang) -> String {
    rewrite(md, &|kind, key, label| match kind {
        "wiki" => {
            let text = match (label, name_of(key)) {
                (Some(lb), _) => lb.to_string(),
                (None, Some((icon, name))) => format!("{icon} {name}"),
                (None, None) => key.to_string(),
            };
            format!("[{}](zwwiki:{})", md_esc(&text), key.replace(' ', ""))
        }
        _ => format!("[{}](zwopen:{})", md_esc(label.unwrap_or(crate::wiki_i18n::tr(lang, "▶ Try it"))), key.trim_start_matches('#').replace(' ', "")),
    })
}

/// Replace every `[[wiki:…]]` / `[[open:…]]` outside code with `f(kind, target, label)`; anything else stays.
fn rewrite(md: &str, f: &dyn Fn(&str, &str, Option<&str>) -> String) -> String {
    let mut out = String::new();
    let mut last = 0;
    for p in open_brackets(md) {
        if p < last {
            continue;
        }
        let after = &md[p + 2..];
        let Some(end) = after.find("]]") else { break };
        let whole = &md[p..p + 2 + end + 2];
        if let Some((kind, t, label)) = links_in(whole).into_iter().next() {
            out.push_str(&md[last..p]);
            out.push_str(&f(kind, &t, label.as_deref()));
            last = p + whole.len();
        }
    }
    out.push_str(&md[last..]);
    out
}

/// Markdown → sanitised HTML for the wiki window. Raw HTML → text, comments dropped, only `http(s):`/`mailto:`
/// links kept (new tab); `[[wiki:]]` → `<a class="wk-ln" data-wiki>`; `[[open:]]` → `<a class="wk-open"
/// data-open>`; GFM alerts (`> [!tip]`) → `blockquote.markdown-alert-tip`. Images are dropped to their alt text.
pub fn render(md: &str, name_of: &dyn Fn(&str) -> Option<(String, String)>, lang: crate::wiki_i18n::Lang) -> String {
    let src = pre(md, name_of, lang);
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_GFM);
    let mut stack: Vec<bool> = vec![];
    let mut evs = vec![];
    for e in Parser::new_ext(&src, opts) {
        match e {
            Event::Html(s) | Event::InlineHtml(s) => {
                if !s.trim_start().starts_with("<!--") {
                    evs.push(Event::Text(s));
                }
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                let d = dest_url.trim();
                if let Some(k) = d.strip_prefix("zwwiki:") {
                    evs.push(Event::Html(format!("<a class=\"wk-ln\" data-wiki=\"{0}\" data-href=\"#wiki={0}\" href=\"#wiki={0}\">", esc(k)).into()));
                    stack.push(true);
                } else if let Some(a) = d.strip_prefix("zwopen:") {
                    evs.push(Event::Html(format!("<a class=\"btn sm wk-open\" data-open=\"#{0}\" href=\"#{0}\">", esc(a)).into()));
                    stack.push(true);
                } else if d.starts_with("https://") || d.starts_with("http://") || d.starts_with("mailto:") {
                    evs.push(Event::Html(format!("<a href=\"{}\" target=\"_blank\" rel=\"noopener noreferrer\">", esc(d)).into()));
                    stack.push(true);
                } else {
                    stack.push(false);
                }
            }
            Event::End(TagEnd::Link) => {
                if stack.pop().unwrap_or(false) {
                    evs.push(Event::Html("</a>".into()));
                }
            }
            Event::Start(Tag::Image { .. }) | Event::End(TagEnd::Image) => {}
            e => evs.push(e),
        }
    }
    let mut out = String::new();
    html::push_html(&mut out, evs.into_iter());
    out
}

/// The same Markdown for an MCP reader: guide markup → `` `key` `` / the address, nothing else changed.
pub fn plain(md: &str, lang: crate::wiki_i18n::Lang) -> String {
    let out = rewrite(md, &|kind, t, label| match (kind, label) {
        ("wiki", Some(l)) => format!("{l} (`{t}`)"),
        ("wiki", None) => format!("`{t}`"),
        _ => format!("[{}: `#{}`]", crate::wiki_i18n::tr(lang, "Try it"), t.trim_start_matches('#')),
    });
    out.lines().filter(|l| marker_keys(l).is_none()).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(k: &str) -> Option<(String, String)> {
        (k == "entity:products").then(|| ("📦".to_string(), "Produkte".to_string()))
    }

    #[test]
    fn render_is_sanitised_and_knows_the_markup() {
        let h = render("Hi <script>alert(1)</script> [[wiki:entity:products]] [[open:e=products&v=2]] [x](../a.md) [y](javascript:alert(1)) [z](https://a.b)\n\n> [!tip]\n> Alt drücken\n\n<!-- wiki:x -->\n![bild](guides/_assets/a.png)", &names, crate::wiki_i18n::Lang::En);
        assert!(!h.contains("<script"), "{h}");
        assert!(h.contains("&lt;script&gt;"));
        assert!(h.contains(r##"<a class="wk-ln" data-wiki="entity:products" data-href="#wiki=entity:products" href="#wiki=entity:products">📦 Produkte</a>"##), "{h}");
        assert!(h.contains(r##"data-open="#e=products&amp;v=2""##), "{h}");
        assert!(h.contains("▶ Try it"));
        assert!(!h.contains("../a.md") && !h.contains("javascript:"), "{h}");
        assert!(h.contains(r#"<a href="https://a.b" target="_blank""#));
        assert!(h.contains("markdown-alert-tip"), "{h}");
        assert!(!h.contains("wiki:x") && !h.contains("<img"), "{h}");
        assert_eq!(plain("a [[wiki:entity:products]] b [[open:#start]]", crate::wiki_i18n::Lang::En), "a `entity:products` b [Try it: `#start`]");
        assert_eq!(plain("a [[open:#start]]", crate::wiki_i18n::Lang::De), "a [Ausprobieren: `#start`]");
        assert!(render("[[open:#start]]", &names, crate::wiki_i18n::Lang::De).contains("▶ Ausprobieren"));
        // markup inside code is an example, not a link
        assert!(links_in("see `[[wiki:<key>]]` and\n```\n[[open:x]]\n```\n[[wiki:a]]").len() == 1);
        assert!(render("`[[wiki:entity:products]]`", &names, crate::wiki_i18n::Lang::En).contains("<code>[[wiki:entity:products]]</code>"));
    }

    #[test]
    fn lead_excerpt_is_one_plain_sentence() {
        // the first complete sentence; what follows is not needed
        assert_eq!(lead_excerpt("Der Hunt fährt Suchen.\nNoch ein Satz.\n", 300), "Der Hunt fährt Suchen.");
        // sub boilerplate, comments and markers never reach the card; slots and links become their text
        let md = "<sub>Module, crate `~/x` (v0.3.0), live since 2026-11-20.</sub>\n\n<!-- wiki:module:x -->\n\nSiehe [Warteschlange](../platform/queue.md) und [[wiki:platform:sse|SSE]] **jetzt**! <br/>\n";
        assert_eq!(lead_excerpt(md, 300), "Siehe Warteschlange und SSE jetzt!");
        // a dot only ends a sentence after a word — versions, dates and file names never end one
        assert_eq!(lead_excerpt("Seit 0.17.0 in tower-queue.md am 2026-11-30 läuft es.\n", 300), "Seit 0.17.0 in tower-queue.md am 2026-11-30 läuft es.");
        // a one-letter abbreviation does not end a sentence
        assert_eq!(lead_excerpt("Läuft gut, z. B. dort. Ende.\n", 300), "Läuft gut, z. B. dort.");
        // text with no sentence inside the budget is cut at a whole word with an ellipsis
        let e = lead_excerpt(&"alpha ".repeat(80), 60);
        assert_eq!(e, "alpha ".repeat(10).trim_end().to_string() + "…");
        // one long word cannot be cut at all: hard cut; empty stays empty
        assert!(lead_excerpt(&"x".repeat(400), 300).chars().count() == 301);
        assert_eq!(lead_excerpt("", 300), "");
    }

    #[test]
    fn module_leads_indexed_by_short_id() {
        let dir = std::env::temp_dir().join(format!("zwleads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("modules")).unwrap();
        std::fs::write(dir.join("modules/mod-hunt.md"), "# Hunt\n\nJagt Anzeigen.\n").unwrap();
        std::fs::write(dir.join("modules/aufbau.md"), "# Aufbau\n\nScannt die Hardware.\n").unwrap();
        let d = Docs::load_lang(&dir, crate::wiki_i18n::Lang::De);
        assert_eq!(d.module_leads.get("hunt").map(String::as_str), Some("Jagt Anzeigen."));
        assert_eq!(d.module_leads.get("aufbau").map(String::as_str), Some("Scannt die Hardware."));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn markers_leads_glossary_guides() {
        let dir = std::env::temp_dir().join(format!("zwdocs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("modules")).unwrap();
        std::fs::create_dir_all(dir.join("platform")).unwrap();
        std::fs::create_dir_all(dir.join("decisions/archive")).unwrap();
        std::fs::create_dir_all(dir.join("guides")).unwrap();
        std::fs::write(dir.join("modules/lab.md"), "# Module `lab`\n\n## What it does\nPaints.\n\n<!-- wiki:action:lab.lab -->\n### Open\nOpens it.\n#### Sub\nmore\n### Next\nno\n").unwrap();
        std::fs::write(dir.join("platform/architecture.md"), "# A\n<!-- wiki:platform:sse -->\n<!-- wiki:platform:events -->\n## SSE\nRows.\n## Other\n").unwrap();
        std::fs::write(dir.join("decisions/archive/0008-xray.md"), "# ADR 0008 — Alt-View\n\nStatus: accepted\n\nBody\n").unwrap();
        std::fs::write(dir.join("glossary.md"), "## UI\n\n| Term | Meaning |\n|---|---|\n| **Alt-View / xray** | The layer (ADR 0008). |\n| **`@entity:id` token** | Ref. |\n").unwrap();
        std::fs::write(dir.join("guides/02-zwei.md"), "---\ntitle: Zwei\nverified: 0.11.0\ngroup: Basics\n---\n# Zwei\n\n## Schritt A\nSiehe [[wiki:entity:products]] und [[open:start]].\n").unwrap();
        std::fs::write(dir.join("guides/01-eins.md"), "# Eins\ntext\n").unwrap();
        let d = Docs::load(&dir);
        assert_eq!(d.prose_of("module:lab")[0].1, "Paints.");
        let a = &d.prose_of("action:lab.lab")[0];
        assert_eq!(a.0, "modules/lab.md");
        assert!(a.1.starts_with("### Open") && a.1.contains("more") && !a.1.contains("no"), "{}", a.1);
        assert_eq!(d.prose_of("platform:sse")[0].1, "## SSE\nRows.");
        assert_eq!(d.prose_of("platform:events").len(), 1);
        assert_eq!(d.adr("0008").unwrap().title, "Alt-View");
        assert_eq!(d.adr("0008").unwrap().status, "accepted");
        assert!(d.adr("0008").unwrap().archived);
        assert_eq!(d.term("alt-view-xray").unwrap().group, "UI");
        assert!(d.term("entity-id-token").is_some());
        assert_eq!(d.guides.iter().map(|g| g.slug.as_str()).collect::<Vec<_>>(), ["eins", "zwei"]);
        assert_eq!(d.guide("zwei").unwrap().verified, "0.11.0");
        assert_eq!(d.guide("zwei").unwrap().group, "Basics");
        assert_eq!(d.guide("eins").unwrap().group, "");
        let l = d.guide_links();
        assert_eq!(l[0], GuideLink { guide: "zwei".into(), step: "Schritt A".into(), kind: "wiki", target: "entity:products".into() });
        assert_eq!(l[1].kind, "open");
        assert!(Docs::load(&dir.join("nope")).root.is_none());
        // extra guide dirs join the same list; duplicate slugs do not overwrite a docs guide
        let extra = dir.join("learn/guides");
        std::fs::create_dir_all(&extra).unwrap();
        std::fs::write(extra.join("07-basics.md"), "---\ntitle: Basics one\ngroup: Basics\n---\nBody\n").unwrap();
        std::fs::write(extra.join("01-eins.md"), "---\ntitle: Shadow\n---\nShadow body\n").unwrap();
        let mut d = Docs::load(&dir);
        d.extend_guides(&extra, crate::wiki_i18n::Lang::En);
        assert_eq!(d.guides.iter().map(|g| g.slug.as_str()).collect::<Vec<_>>(), ["basics", "eins", "zwei"]);
        assert_eq!(d.guide("basics").unwrap().group, "Basics");
        assert_eq!(d.guide("eins").unwrap().title, "Eins");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
