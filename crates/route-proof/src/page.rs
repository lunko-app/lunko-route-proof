//! One document, written twice: as Markdown, and as a page that opens by itself and loads nothing.

use std::fmt::Write;

pub enum Part {
    Head(String),
    Text(String),
    List(Vec<String>),
    Table(Vec<&'static str>, Vec<Vec<String>>),
    /// What most readers do not need at once.
    More(String, Vec<Part>),
}

pub fn text(text: impl Into<String>) -> Part {
    Part::Text(text.into())
}

pub fn head(text: impl Into<String>) -> Part {
    Part::Head(text.into())
}

/// The document as Markdown.
pub fn markdown(title: &str, state: &str, parts: &[Part]) -> String {
    let mut out = format!("# {title}\n\n**{state}**\n");
    write_markdown(&mut out, parts, 2);
    out
}

fn write_markdown(out: &mut String, parts: &[Part], level: usize) {
    for part in parts {
        let _ = match part {
            Part::Head(text) => writeln!(out, "\n{} {text}", "#".repeat(level)),
            Part::Text(text) => writeln!(out, "\n{text}"),
            Part::List(items) => {
                let _ = writeln!(out);
                items.iter().try_for_each(|item| writeln!(out, "- {item}"))
            }
            Part::Table(names, rows) => {
                let _ = writeln!(out, "\n| {} |", names.join(" | "));
                let _ = writeln!(out, "|{}", "---|".repeat(names.len()));
                rows.iter().try_for_each(|row| {
                    let cells: Vec<String> =
                        row.iter().map(|cell| cell.replace('|', "\\|")).collect();
                    writeln!(out, "| {} |", cells.join(" | "))
                })
            }
            Part::More(title, parts) => {
                let _ = writeln!(out, "\n{} {title}", "#".repeat(level));
                write_markdown(out, parts, level + 1);
                Ok(())
            }
        };
    }
}

/// The page's own rules forbid it to load anything, whoever opens it and wherever.
const HEAD: &str = "<!doctype html>\n<html lang=\"en\">\n<meta charset=\"utf-8\">\n\
    <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\n\
    <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n";
const STYLE: &str = "
:root{--paper:#f8f5ef;--card:#fff;--ink:#151412;--soft:#46413c;--line:#e0d9ce;--mark:#795939;--good:#2c7909;
--good-bg:#edfde5;--bad:#d3054b;--bad-bg:#ffecf2;--wait:#9a5b04;--wait-bg:#fff3e1;color-scheme:light dark}
@media (prefers-color-scheme:dark){:root{--paper:#242322;--card:#2f2d2b;--ink:#f8f5ef;--soft:#bdb8b1;
--line:#514d48;--mark:#e4c49e;--good:#72f038;--good-bg:#29361f;--bad:#fc7ba7;--bad-bg:#43262f;--wait:#f99e22;
--wait-bg:#40301b}}
*{box-sizing:border-box}
body{margin:0;background:var(--paper);color:var(--ink);font:16px/1.55 system-ui,'Segoe UI',sans-serif}
main{max-width:62rem;margin:0 auto;padding:3rem 1.25rem 5rem}
h1{font-size:clamp(1.7rem,4vw,2.5rem);line-height:1.15;letter-spacing:-.02em;margin:.9rem 0 1rem;text-wrap:balance}
h2{font-size:1.3rem;line-height:1.25;margin:2.8rem 0 .7rem;text-wrap:balance}
h3{font-size:1.05rem;margin:1.8rem 0 .5rem}
p{margin:.7rem 0;max-width:46rem}
ul{margin:.7rem 0;padding-left:1.2rem;max-width:46rem}
li{margin:.3rem 0}
.state{display:inline-block;padding:.35rem .9rem;border-radius:99px;font-weight:650}
.good{color:var(--good);background:var(--good-bg)}
.bad{color:var(--bad);background:var(--bad-bg)}
.wait{color:var(--wait);background:var(--wait-bg)}
.wide{overflow-x:auto;margin:1rem 0;border:1px solid var(--line);border-radius:12px;background:var(--card)}
table{border-collapse:collapse;width:100%;font-size:.94rem}
th,td{text-align:left;vertical-align:top;padding:.6rem .9rem;border-top:1px solid var(--line);
overflow-wrap:break-word;min-width:6rem}
thead th{border-top:0;color:var(--soft);font-weight:600}
code{font:.88em/1.4 ui-monospace,Consolas,monospace;overflow-wrap:anywhere}
td code{white-space:nowrap}
details{margin:1rem 0;border-top:1px solid var(--line)}
summary{cursor:pointer;padding:.9rem 0;font-weight:600;color:var(--mark)}
summary:focus-visible{outline:2px solid var(--mark);outline-offset:3px;border-radius:4px}
";

/// The document as a page.
pub fn html(title: &str, state: (&str, &str), parts: &[Part]) -> String {
    let (kind, words) = state;
    let title = escaped(title);
    let mut out = format!(
        "{HEAD}<title>{title}</title>\n<style>{STYLE}</style>\n<main>\n<p class=\"state {kind}\">{}</p>\n\
         <h1>{title}</h1>\n",
        escaped(words)
    );
    write_html(&mut out, parts, 2);
    out.push_str("</main>\n</html>\n");
    out
}

fn write_html(out: &mut String, parts: &[Part], level: usize) {
    for part in parts {
        let _ = match part {
            Part::Head(text) => writeln!(out, "<h{level}>{}</h{level}>", inline(text)),
            Part::Text(text) => writeln!(out, "<p>{}</p>", inline(text)),
            Part::List(items) => {
                let items: String = items
                    .iter()
                    .map(|item| format!("<li>{}</li>\n", inline(item)))
                    .collect();
                writeln!(out, "<ul>\n{items}</ul>")
            }
            Part::Table(names, rows) => {
                let head: String = names
                    .iter()
                    .map(|name| format!("<th scope=\"col\">{}</th>", inline(name)))
                    .collect();
                let rows: String = rows
                    .iter()
                    .map(|row| {
                        let cells: String = row
                            .iter()
                            .map(|cell| format!("<td>{}</td>", inline(cell)))
                            .collect();
                        format!("<tr>{cells}</tr>\n")
                    })
                    .collect();
                writeln!(
                    out,
                    "<div class=\"wide\"><table>\n<thead><tr>{head}</tr></thead>\n<tbody>\n{rows}</tbody>\n\
                     </table></div>"
                )
            }
            Part::More(title, parts) => {
                let _ = writeln!(out, "<details>\n<summary>{}</summary>", inline(title));
                write_html(out, parts, level + 1);
                writeln!(out, "</details>")
            }
        };
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The two marks of Markdown this document uses inside a line: code and strong words.
fn inline(text: &str) -> String {
    let marked = |text: &str, mark: &str, tag: &str| -> String {
        let mut out = String::new();
        for (n, piece) in text.split(mark).enumerate() {
            if n % 2 == 1 {
                let _ = write!(out, "<{tag}>{piece}</{tag}>");
            } else {
                out.push_str(piece);
            }
        }
        out
    };
    marked(&marked(&escaped(text), "`", "code"), "**", "strong")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_shows_words_from_outside_as_words() {
        let parts = [
            text("A host named `<script>alert(1)</script>` and **strong** words"),
            Part::Table(vec!["Host"], vec![vec!["a|b \"c\"".into()]]),
        ];
        let page = html("A & B", ("good", "PROVEN"), &parts);
        assert!(page.contains("<code>&lt;script&gt;alert(1)&lt;/script&gt;</code>"));
        assert!(page.contains("<strong>strong</strong>") && page.contains("<h1>A &amp; B</h1>"));
        assert!(!page.contains("<script"));
        assert!(page.contains("a|b &quot;c&quot;"));
        assert!(page.contains("default-src 'none'"));
        assert!(markdown("A", "PROVEN", &parts).contains("| a\\|b \"c\" |"));
    }
}
