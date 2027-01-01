//! The summary report written out: Markdown, or one HTML page with its styles inside and no
//! scripts or outside links. All text from the log is escaped.

use crate::monitor_report_export::{Summary, utc_time};
use crate::response_value_series::ValueReport;

/// A table of the report: title, column names and rows of cells.
type Table = (&'static str, Vec<&'static str>, Vec<Vec<String>>);

fn tables(summary: &Summary) -> Vec<Table> {
    let k = &summary.kpis;
    let numbers = [
        ("Requests", k.requests.to_string()),
        ("Errors", k.errors.to_string()),
        ("Error rate", format!("{:.1}%", k.error_rate * 100.)),
        ("Median duration", format!("{} ms", k.p50_ms)),
        ("Average duration", format!("{} ms", k.avg_ms)),
        ("p95 duration", format!("{} ms", k.p95_ms)),
        ("p99 duration", format!("{} ms", k.p99_ms)),
        ("Blocked", k.blocked.to_string()),
        ("Denied", k.denied.to_string()),
        ("Cancelled", k.cancelled.to_string()),
    ];
    let daily = summary.step_ms >= 86_400_000;
    let steps = summary.steps.iter().map(|b| {
        let time = utc_time(b.at_ms);
        let time = time[..if daily { 10 } else { 16 }].to_string();
        let total = b.user + b.chat + b.mcp + b.schedule;
        [time, total.to_string(), b.user.to_string(), b.chat.to_string(), b.mcp.to_string(), b.schedule.to_string()].to_vec()
    });
    let failing = summary.failing.iter().map(|f| vec![f.method.clone(), f.url_or_path.clone(), f.failures.to_string(), f.total.to_string()]);
    let latency = summary.latency.iter().map(|l| {
        let ms = |v: u64| format!("{v} ms");
        vec![l.method.clone(), l.url_or_path.clone(), l.count.to_string(), format!("{:.1}%", l.error_rate() * 100.), ms(l.p50_ms), ms(l.p95_ms), ms(l.p99_ms)]
    });
    let mut tables = vec![
        ("Summary", vec!["Measure", "Value"], numbers.map(|(name, value)| vec![name.to_string(), value]).to_vec()),
        (if daily { "Requests per day (UTC)" } else { "Requests per hour (UTC)" }, vec!["Time", "Total", "You", "AI chat", "MCP agents", "Schedule"], steps.collect()),
        ("Top failing requests", vec!["Method", "Request", "Failures", "Sent"], failing.collect()),
        ("Slowest requests by p95", vec!["Method", "Request", "Sent", "Error rate", "p50", "p95", "p99"], latency.collect()),
    ];
    if !summary.values.is_empty() {
        tables.push(("Values from responses", vec!["Panel", "Request", "Value", "Per bucket", "Time (UTC)", "Number", "Unit"], value_rows(&summary.values)));
    }
    tables
}

/// Bucketed numbers only.
fn value_rows(values: &[ValueReport]) -> Vec<Vec<String>> {
    let rows = values.iter().flat_map(|ValueReport { panel, rule, series }| {
        series.points.iter().map(move |point| {
            vec![panel.title.clone(), panel.request.clone(), rule.path.clone(), rule.aggregate.name().to_string(), utc_time(point.at_ms)[..16].to_string(), point.y.to_string(), rule.unit.clone()]
        })
    });
    rows.collect()
}

fn markdown_cell(text: &str) -> String {
    // A pipe ends a cell, an angle bracket is HTML in many viewers, and the others make links, pictures that are
    // loaded when the report is opened, code and emphasis.
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '&' => out.push_str("&amp;"),
            '\n' | '\r' => out.push(' '),
            '\\' | '|' | '[' | ']' | '(' | ')' | '!' | '`' | '*' | '_' | '~' | '#' => out.extend(['\\', c]),
            _ => out.push(c),
        }
    }
    out
}

pub fn markdown(summary: &Summary, range: &str) -> String {
    let mut out = format!("# Request report\n\n{}\n", markdown_cell(range));
    for (title, columns, rows) in tables(summary) {
        out.push_str(&format!("\n## {title}\n\n"));
        if rows.is_empty() {
            out.push_str("Nothing in this range.\n");
            continue;
        }
        out.push_str(&format!("| {} |\n|{}\n", columns.join(" | "), " --- |".repeat(columns.len())));
        for row in rows {
            out.push_str(&format!("| {} |\n", row.iter().map(|c| markdown_cell(c)).collect::<Vec<_>>().join(" | ")));
        }
    }
    out
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

const STYLE: &str = "body{background:#181716;color:#e8e6e3;font:14px/1.45 system-ui,sans-serif;max-width:900px;margin:32px auto;padding:0 16px}\
h1{margin:0}h2{margin:28px 0 8px;font-size:16px}p{color:#a8a39d;margin:4px 0}\
table{border-collapse:collapse;width:100%}th,td{text-align:left;padding:5px 10px;border-bottom:1px solid #383532;overflow-wrap:anywhere}\
th{color:#aab0ff;font-weight:600}i{display:block;height:6px;background:#7c84ff;border-radius:3px}";

pub fn html(summary: &Summary, range: &str) -> String {
    let mut out = format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>Request report</title><style>{STYLE}</style></head><body>\n<h1>Request report</h1>\n<p>{}</p>\n",
        escape(range)
    );
    let peak = summary.steps.iter().map(|b| b.user + b.chat + b.mcp + b.schedule).max().unwrap_or(1).max(1);
    for (index, (title, mut columns, rows)) in tables(summary).into_iter().enumerate() {
        out.push_str(&format!("<h2>{title}</h2>\n"));
        if rows.is_empty() {
            out.push_str("<p>Nothing in this range.</p>\n");
            continue;
        }
        // The time table also draws its totals as bars.
        let bars = index == 1;
        if bars {
            columns.push("Share of busiest");
        }
        out.push_str(&format!("<table><tr>{}</tr>\n", columns.iter().map(|c| format!("<th>{c}</th>")).collect::<String>()));
        for row in rows {
            let mut cells: String = row.iter().map(|c| format!("<td>{}</td>", escape(c))).collect();
            if bars {
                let percent = row[1].parse::<u32>().unwrap_or(0) * 100 / peak;
                cells.push_str(&format!("<td style=\"width:30%\"><i style=\"width:{percent}%\"></i></td>"));
            }
            out.push_str(&format!("<tr>{cells}</tr>\n"));
        }
        out.push_str("</table>\n");
    }
    out.push_str("</body></html>\n");
    out
}
