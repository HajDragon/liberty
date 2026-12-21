//! How long each request took, read from a log of Liberty's own that Nginx writes.

use crate::stack::Stack;
use anyhow::{bail, Result};
use serde::Serialize;
use std::collections::BTreeMap;

pub const LOG: &str = "timing.log";
/// The query string is left out: it can carry tokens. The path comes last.
pub(crate) const NGINX: &str = "    map $request_uri $liberty_path { \"~^(?<liberty_p>[^?]*)\" $liberty_p; }\n    \
    log_format liberty_timing '$msec $host $request_method $status $request_time $liberty_path';\n";

const EDGES: [u32; 6] = [25, 50, 100, 250, 500, 1000];
const BARS: usize = 30;
const ASSETS: [&str; 14] =
    ["css", "js", "mjs", "map", "png", "jpg", "jpeg", "gif", "svg", "ico", "webp", "woff", "woff2", "ttf"];

#[derive(Serialize, Clone, Debug)]
pub struct Request {
    /// Seconds since 1970.
    pub at: f64,
    pub method: String,
    pub path: String,
    pub status: u16,
    pub ms: u32,
}

#[derive(Serialize, Debug)]
pub struct Route {
    pub method: String,
    pub path: String,
    pub count: usize,
    pub p50: u32,
    pub p95: u32,
}

#[derive(Serialize, Debug, Default)]
pub struct Timing {
    pub enabled: bool,
    pub total: usize,
    /// Answers of 500 and up.
    pub errors: usize,
    pub p50: u32,
    pub p95: u32,
    /// Requests under 25, 50, 100, 250, 500 ms, 1 s, and slower.
    pub histogram: [usize; 7],
    /// Requests per equal slice of the time between `from` and `to`.
    pub throughput: Vec<usize>,
    pub from: f64,
    pub to: f64,
    pub routes: Vec<Route>,
    /// Newest first.
    pub recent: Vec<Request>,
}

fn parse(line: &str, site: &str) -> Option<Request> {
    let mut f = line.splitn(6, ' ');
    let at = f.next()?.parse().ok()?;
    let host = f.next()?.strip_suffix(".test")?;
    if host != site && !host.ends_with(&format!(".{site}")) {
        return None;
    }
    let method = f.next()?.to_string();
    let status = f.next()?.parse().ok()?;
    let ms = (f.next()?.parse::<f64>().ok()? * 1000.0).round() as u32;
    let path = f.next()?.trim_end().to_string();
    let file = path.rsplit('/').next().unwrap_or("");
    let asset = file.rsplit_once('.').is_some_and(|(_, e)| ASSETS.contains(&e.to_ascii_lowercase().as_str()));
    // 101 is a WebSocket: its time is how long it stayed open.
    (path.starts_with('/') && !asset && status != 101).then_some(Request { at, method, path, status, ms })
}

/// `/orders/42` and `/orders/57` are one route. Nginx does not know the application's routes, so this guesses.
fn route(path: &str) -> String {
    let part = |p: &str| {
        let digits = p.bytes().filter(u8::is_ascii_digit).count();
        let hex = p.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
        let ulid = p.len() == 26 && digits > 0 && p.bytes().all(|b| b.is_ascii_alphanumeric());
        if !p.is_empty() && digits == p.len() || ulid || p.len() >= 8 && digits > 0 && hex {
            ":id".to_string()
        } else {
            p.to_string()
        }
    };
    path.split('/').map(part).collect::<Vec<_>>().join("/")
}

/// The value that `percent` of a sorted list stays under.
fn percentile(sorted: &[u32], percent: usize) -> u32 {
    sorted.get((sorted.len() * percent).div_ceil(100).saturating_sub(1)).copied().unwrap_or(0)
}

/// `minutes` back from `now`; 0 for everything in the log.
fn summarize(log: &str, site: &str, minutes: u32, now: f64) -> Timing {
    let since = if minutes == 0 { 0.0 } else { now - f64::from(minutes) * 60.0 };
    let mut seen: Vec<Request> = log.lines().filter_map(|l| parse(l, site)).filter(|r| r.at >= since).collect();
    seen.sort_by(|a, b| b.at.total_cmp(&a.at));
    let mut out = Timing { total: seen.len(), to: now, ..Default::default() };
    out.from = if minutes == 0 { seen.last().map_or(now, |r| r.at) } else { since };
    out.throughput = vec![0; BARS];
    let span = (out.to - out.from).max(1.0);
    let mut all = Vec::with_capacity(seen.len());
    let mut routes: BTreeMap<(String, String), Vec<u32>> = BTreeMap::new();
    for r in &seen {
        out.errors += usize::from(r.status >= 500);
        out.histogram[EDGES.iter().position(|&e| r.ms < e).unwrap_or(EDGES.len())] += 1;
        out.throughput[(((r.at - out.from) / span * BARS as f64) as usize).min(BARS - 1)] += 1;
        all.push(r.ms);
        routes.entry((r.method.clone(), route(&r.path))).or_default().push(r.ms);
    }
    all.sort_unstable();
    (out.p50, out.p95) = (percentile(&all, 50), percentile(&all, 95));
    out.routes = routes
        .into_iter()
        .map(|((method, path), mut ms)| {
            ms.sort_unstable();
            Route { method, path, count: ms.len(), p50: percentile(&ms, 50), p95: percentile(&ms, 95) }
        })
        .collect();
    out.routes.sort_by_key(|r| std::cmp::Reverse(r.p95));
    out.routes.truncate(50);
    seen.truncate(100);
    out.recent = seen;
    out
}

impl Stack {
    pub fn timing(&self, name: &str, minutes: u32) -> Result<Timing> {
        if !crate::sites::valid_name(name) {
            bail!("no such site");
        }
        // shortcut: only the last 4 MB (about 60,000 requests) is read; keep totals elsewhere if that is too short.
        let log = crate::util::tail_file(&self.root.logs().join(LOG), 4 << 20);
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        Ok(Timing { enabled: self.settings().timing, ..summarize(&log, name, minutes, now) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOG: &str = "\
1000.000 shop.test GET 200 0.020 /orders/42
1001.000 shop.test GET 500 0.300 /orders/57
1002.000 api.shop.test POST 302 2.000 /checkout
1003.000 shop.test GET 200 0.001 /build/app.css
1004.000 shop.test GET 101 90.000 /app/key
1005.000 blog.test GET 200 0.010 /
1006.000 myshop.test GET 200 0.010 /
half a li";

    #[test]
    fn counts_only_this_sites_requests() {
        let t = summarize(LOG, "shop", 0, 1010.0);
        assert_eq!((t.total, t.errors, t.p50, t.p95), (3, 1, 300, 2000));
        assert_eq!(t.histogram, [1, 0, 0, 0, 1, 0, 1]);
        assert_eq!(t.throughput.iter().sum::<usize>(), 3);
        assert_eq!(t.recent[0].path, "/checkout");
        let routes: Vec<_> = t.routes.iter().map(|r| (r.path.as_str(), r.count, r.p95)).collect();
        assert_eq!(routes, [("/checkout", 1, 2000), ("/orders/:id", 2, 300)]);
        assert_eq!(summarize(LOG, "shop", 1, 1061.5).total, 1);
    }

    #[test]
    fn ids_in_a_path_become_one_route() {
        assert_eq!(route("/u/7/f47ac10b-58cc-4372-a567-0e02b2c3d479"), "/u/:id/:id");
        assert_eq!(route("/p/01ARZ3NDEKTSV4RRFFQ69G5FAV/edit"), "/p/:id/edit");
        assert_eq!(route("/api/v2/facade"), "/api/v2/facade");
    }
}
