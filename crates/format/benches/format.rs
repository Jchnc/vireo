//! How long each formatter takes on a file of about 200 KB, made of many small unformatted
//! pieces: `cargo bench -p vireo-format`.

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use vireo_format::{Language, Options, format};

fn repeat(count: usize, piece: impl Fn(usize) -> String) -> String {
    (0..count).map(piece).collect()
}

fn samples() -> Vec<(&'static str, Language, String)> {
    vec![
        (
            "xml",
            Language::Xml,
            format!(
                "<root>{}</root>",
                repeat(1500, |i| format!(
                    "<item id=\"{i}\" name=\"n{i}\" enabled=\"true\"><name>Item {i}</name><tags><tag>a</tag><tag>b</tag></tags><!-- {i} --></item>\n"
                ))
            ),
        ),
        (
            "json",
            Language::Json,
            format!(
                "[{}]",
                (0..1800)
                    .map(|i| format!(
                        "{{\"id\":{i},\"name\":\"item {i}\",\"tags\":[\"a\",\"b\"],\"nested\":{{\"x\":{i},\"y\":[1,2,3]}}}}"
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
        ),
        (
            "javascript",
            Language::JavaScript,
            repeat(1500, |i| {
                format!(
                    "export function f{i}(a,b=2){{const x=a?.b??[1,2,3].map(n=>n*{i});if(x>b)return x;else{{return b}}}}\n"
                )
            }),
        ),
        (
            "typescript",
            Language::TypeScript,
            repeat(1300, |i| {
                format!(
                    "export interface I{i}<T>{{a:number;b?:string;c:Array<T>}}\nexport const f{i}=<T,>(v:I{i}<T>):T[]=>v.c.filter(x=>x!==undefined) as T[]\n"
                )
            }),
        ),
        (
            "css",
            Language::Css,
            repeat(2500, |i| {
                format!(".c{i}>a:hover,.d{i}{{color:#ABCDEF;margin:0 0 .5em;transition:opacity .3s ease,transform .3s ease}}\n")
            }),
        ),
        (
            "markdown",
            Language::Markdown,
            repeat(2500, |i| {
                format!("## Heading {i}\n\nSome *emphasis*  and __strong__ text in paragraph {i}.\n\n* one\n* two\n\n")
            }),
        ),
        (
            "html",
            Language::Html,
            format!(
                "<html><body>{}</body></html>",
                repeat(1500, |i| format!(
                    "<div class=\"a   b\"><p>Paragraph {i} with <b>bold</b> and <a href=\"/x/{i}\">link</a>.</p><ul><li>1</li><li>2</li></ul></div>\n"
                ))
            ),
        ),
    ]
}

fn formatting(c: &mut Criterion) {
    let options = Options::default();
    let mut group = c.benchmark_group("format");
    group.sample_size(10);
    for (name, language, text) in samples() {
        group.throughput(Throughput::Bytes(text.len() as u64));
        group.bench_function(name, |b| {
            b.iter(|| format(language, &text, &options).expect("formats"));
        });
    }
    group.finish();
}

fn diffing(c: &mut Criterion) {
    let options = Options::default();
    let (_, language, text) = samples().swap_remove(1);
    let formatted = format(language, &text, &options).expect("formats");
    c.bench_function("diff/json", |b| {
        b.iter(|| vireo_format::diff(&text, &formatted));
    });
}

criterion_group!(benches, formatting, diffing);
criterion_main!(benches);
