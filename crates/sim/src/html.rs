//! report.html and best.html: static pages with inline SVG, no JavaScript. Tables are the flattened input and report
//! (every value, not a selection), so a new report field shows up without changes here.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::report::RunReport;
use crate::scenario::{flatten, Scenario};
use crate::score::Score;

const PALETTE: [&str; 8] = ["#d4580b", "#2a7f62", "#3b6fb6", "#a23b72", "#8a7a1c", "#5b8c2a", "#6f4fb0", "#1c8aa8"];

const CSS: &str = "body{font:15px/1.5 system-ui,sans-serif;margin:24px auto;max-width:1040px;padding:0 18px;color:#11201f;background:#fff}\
h1{font-size:26px;margin:0 0 4px}h2{font-size:19px;margin:28px 0 8px;border-top:1px solid #d3e1de;padding-top:14px}\
table{border-collapse:collapse;width:100%;font-size:13px;margin:6px 0 12px}th,td{border:1px solid #d3e1de;padding:4px 7px;text-align:left;vertical-align:top}\
th{background:#f4f8f7}td.n{text-align:right;font-variant-numeric:tabular-nums}\
.bar{display:flex;align-items:center;gap:10px;margin:4px 0}.bar span.l{width:120px}.bar .t{flex:1;background:#eef4f2;height:14px;border-radius:3px}\
.bar .f{height:14px;background:#2a7f62;border-radius:3px}.mute{color:#4d6260}svg{width:100%;height:auto;border:1px solid #d3e1de;background:#fcfefd}\
pre{background:#f4f8f7;padding:8px;overflow-x:auto;font-size:12px}";

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn rows_of(v: &Value) -> Vec<(String, String)> {
    let mut m = BTreeMap::new();
    flatten(v, "", &mut m);
    m.into_iter().collect()
}

fn table(title: &str, rows: &[(String, String)]) -> String {
    let mut out = format!("<h2>{}</h2>\n<table>\n<tr><th>key</th><th>value</th></tr>\n", esc(title));
    for (k, v) in rows {
        let class = if v.parse::<f64>().is_ok() { " class=\"n\"" } else { "" };
        out.push_str(&format!("<tr><td>{}</td><td{class}>{}</td></tr>\n", esc(k), esc(v)));
    }
    out.push_str("</table>\n");
    out
}

/// A line chart in an inline SVG: each series is (name, colour, points). Axes start at 0 on y.
pub fn line_chart(title: &str, xlabel: &str, series: &[(String, String, Vec<[f64; 2]>)]) -> String {
    let (w, h, pad) = (960.0f64, 260.0f64, 44.0f64);
    let xmax = series.iter().flat_map(|s| s.2.iter().map(|p| p[0])).fold(0.0f64, f64::max).max(1e-9);
    let ymax = series.iter().flat_map(|s| s.2.iter().map(|p| p[1])).fold(0.0f64, f64::max).max(1e-9);
    let x = |v: f64| pad + (v / xmax) * (w - 2.0 * pad);
    let y = |v: f64| h - pad - (v / ymax) * (h - 2.0 * pad);
    let mut svg = format!(
        "<h2>{}</h2>\n<svg viewBox=\"0 0 {w} {h}\" role=\"img\" aria-label=\"{}\">\n",
        esc(title),
        esc(title)
    );
    svg.push_str(&format!(
        "<line x1=\"{pad}\" y1=\"{0}\" x2=\"{1}\" y2=\"{0}\" stroke=\"#8aa39f\"/><line x1=\"{pad}\" y1=\"{pad}\" x2=\"{pad}\" y2=\"{0}\" stroke=\"#8aa39f\"/>\n",
        h - pad,
        w - pad
    ));
    svg.push_str(&format!(
        "<text x=\"{pad}\" y=\"{}\" font-size=\"12\" fill=\"#4d6260\">0</text><text x=\"4\" y=\"{}\" font-size=\"12\" fill=\"#4d6260\">{}</text><text x=\"{}\" y=\"{}\" font-size=\"12\" fill=\"#4d6260\" text-anchor=\"end\">{} ({})</text>\n",
        h - pad + 14.0,
        pad + 4.0,
        format_num(ymax),
        w - pad,
        h - pad + 14.0,
        format_num(xmax),
        esc(xlabel)
    ));
    for (name, colour, pts) in series {
        if pts.is_empty() {
            continue;
        }
        let d: Vec<String> = pts.iter().map(|p| format!("{:.1},{:.1}", x(p[0]), y(p[1]))).collect();
        svg.push_str(&format!(
            "<polyline fill=\"none\" stroke=\"{colour}\" stroke-width=\"2\" points=\"{}\"><title>{}</title></polyline>\n",
            d.join(" "),
            esc(name)
        ));
    }
    let mut lx = pad;
    for (name, colour, _) in series {
        svg.push_str(&format!(
            "<rect x=\"{lx}\" y=\"{}\" width=\"12\" height=\"12\" fill=\"{colour}\"/><text x=\"{}\" y=\"{}\" font-size=\"12\">{}</text>\n",
            pad - 30.0,
            lx + 16.0,
            pad - 20.0,
            esc(name)
        ));
        lx += 16.0 + 8.0 * name.len() as f64 + 18.0;
    }
    svg.push_str("</svg>\n");
    svg
}

fn format_num(v: f64) -> String {
    if (v - v.round()).abs() < 1e-9 { format!("{v:.0}") } else { format!("{v:.2}") }
}

/// Horizontal bars for values in [0, 1].
pub fn bars(title: &str, items: &[(String, f64)]) -> String {
    let mut out = format!("<h2>{}</h2>\n", esc(title));
    for (label, v) in items {
        let pct = (v.clamp(0.0, 1.0) * 100.0).round();
        out.push_str(&format!(
            "<div class=\"bar\"><span class=\"l\">{}</span><div class=\"t\"><div class=\"f\" style=\"width:{pct}%\"></div></div><span>{:.2}</span></div>\n",
            esc(label),
            v
        ));
    }
    out
}

/// A duration as h/m/s: "1 h 00 m 00 s", "37 m 31 s", "5 s". Whole seconds, rounded; non-finite reads as 0.
pub fn duration(secs: f64) -> String {
    let total = if secs.is_finite() { secs.max(0.0).round() as u64 } else { 0 };
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h} h {m:02} m {s:02} s")
    } else if m > 0 {
        format!("{m} m {s:02} s")
    } else {
        format!("{s} s")
    }
}

/// The Extinctions section: the founder species that died out, with their sim time, and a count of the born ones.
pub fn extinctions_section(r: &RunReport) -> String {
    let mut out = String::from("<h2>Extinctions</h2>\n");
    let founders: Vec<_> = r.extinctions.iter().filter(|e| e.founder).collect();
    if founders.is_empty() {
        out.push_str("<p><strong>No species went extinct</strong></p>\n");
    } else {
        out.push_str("<ul>\n");
        for e in founders {
            out.push_str(&format!("<li><strong>{}</strong> went extinct at {} sim</li>\n", esc(&e.species), duration(e.at_s)));
        }
        out.push_str("</ul>\n");
    }
    let born = r.extinctions.iter().filter(|e| !e.founder).count();
    out.push_str(&format!("<p class=\"mute\">Born species that went extinct: {born}</p>\n"));
    out
}

/// The report page of one run.
pub fn report_html(s: &Scenario, r: &RunReport, score: &Score) -> String {
    let input = serde_json::to_value(s).unwrap_or(Value::Null);
    let mut out = String::new();
    out.push_str(&format!(
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>sim run seed {}</title><style>{CSS}</style></head><body>\n",
        s.seed()
    ));
    out.push_str(&format!(
        "<h1>Run report: seed {}, {} sim time at x{}</h1>\n<p class=\"mute\">took {} wall time · score {:.1} (sim score {:.1}) · ended by {} at {} sim · {} on {}</p>\n",
        s.seed(),
        duration(s.run.seconds),
        format_num(s.run.speed),
        duration(r.wall_s),
        score.total,
        score.sim_score,
        esc(&r.ended_by),
        duration(r.sim_s),
        esc(&s.machine.computer),
        esc(&s.machine.platform)
    ));
    out.push_str(&extinctions_section(r));
    if let Some(g) = &score.gate {
        out.push_str(&format!("<p><strong>Score gate:</strong> {}</p>\n", esc(g)));
    }
    if let Some(st) = &r.stopped {
        out.push_str(&format!(
            "<p class=\"stop\" style=\"color:#b00020;border:1px solid #b00020;padding:8px 10px;border-radius:4px\"><strong>Stopped by the map-time watchdog</strong> at {} sim ({} wall): {}. The score is computed as usual, with survival measured up to the stop.</p>\n",
            duration(st.at_sim_s),
            duration(st.at_wall_s),
            esc(&st.reason)
        ));
    }

    let parts = [
        ("Survival", score.parts.survival),
        ("Stability", score.parts.stability),
        ("Reproduction", score.parts.reproduction),
        ("Behaviour", score.parts.behaviour),
        ("Performance", score.parts.performance),
    ];
    let items: Vec<(String, f64)> = parts.iter().map(|(n, v)| (n.to_string(), *v)).collect();
    out.push_str(&bars("Score parts (0 to 1)", &items));

    let mut life: Vec<(String, String, Vec<[f64; 2]>)> = vec![("total".into(), "#11201f".into(), r.curve.clone())];
    for (k, (name, pts)) in r.curves.iter().enumerate() {
        life.push((name.clone(), PALETTE[k % PALETTE.len()].into(), pts.clone()));
    }
    out.push_str(&line_chart("Creature count over sim time", "sim s", &life));

    let fps_series = vec![("FPS".to_string(), "#3b6fb6".to_string(), r.fps.curve.clone())];
    out.push_str(&line_chart("FPS per wall second", "wall s", &fps_series));
    let map_series = vec![("map ms per tick".to_string(), "#b6603b".to_string(), r.fps.map_ms_curve.clone())];
    out.push_str(&line_chart(
        &format!(
            "Colour map + physics ms per tick, per wall second (avg {:.1}: colour {:.1}, physics {:.1}; worst second {:.1})",
            r.fps.map_ms_avg, r.fps.color_ms_avg, r.fps.physics_ms_avg, r.fps.map_ms_max
        ),
        "wall s",
        &map_series,
    ));

    if let Value::Object(map) = &input {
        for (k, v) in map {
            out.push_str(&table(&format!("Input: {k}"), &rows_of(v)));
        }
    }
    let output = serde_json::to_value(r).unwrap_or(Value::Null);
    if let Value::Object(map) = &output {
        for (k, v) in map {
            if k == "curve" || k == "curves" {
                continue;
            }
            out.push_str(&table(&format!("Report: {k}"), &rows_of(v)));
        }
    }
    out.push_str(&table("Score", &rows_of(&serde_json::to_value(score).unwrap_or(Value::Null))));
    out.push_str("</body></html>\n");
    out
}

/// A complete small page with a title, the given body and the shared CSS.
pub fn page(title: &str, body: &str) -> String {
    format!(
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>{}</title><style>{CSS}</style></head><body>\n{body}</body></html>\n",
        esc(title)
    )
}

pub fn esc_text(s: &str) -> String {
    esc(s)
}

pub fn key_value_table(title: &str, v: &Value) -> String {
    table(title, &rows_of(v))
}

pub fn table_rows(title: &str, rows: &[(String, String)]) -> String {
    table(title, rows)
}
