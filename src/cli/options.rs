use super::*;
use std::collections::BTreeMap;
#[derive(Default)]
pub(super) struct Args {
    pub pos: Vec<String>,
    opts: BTreeMap<String, String>,
    pub defines: Vec<String>,
    pub offset: usize,
    pub limit: usize,
}
impl Args {
    pub fn get(&self, k: &str) -> Option<&str> {
        self.opts.get(k).map(String::as_str)
    }
    pub fn has(&self, k: &str) -> bool {
        self.opts.contains_key(k)
    }
    pub fn parse(argv: &[OsString]) -> Result<Self, String> {
        let mut a = Self::default();
        let mut it = argv
            .iter()
            .map(|v| v.to_str().ok_or("Expected Unicode arguments"));
        let cmd = it.next().ok_or(HELP)??;
        let (min, max, allowed) = match cmd {
            "validate" | "issues" => (1, 1, ""),
            "inspect" => (1, 2, "id scope details"),
            "analyze" => (1, 1, "top define defines output"),
            "diff" => (1, 1, "rtl rdl analysis top define defines scope details"),
            "search" => (2, 2, "type scope"),
            "references" => (2, 2, ""),
            "registers" => (1, 2, ""),
            "trace" => (2, 3, "summary reachable from-bits to-bits"),
            "connections" => (2, 2, "driver load"),
            _ => return Err(HELP.into()),
        };
        while let Some(s) = it.next() {
            let s = s?;
            let Some(k) = s.strip_prefix("--") else {
                a.pos.push(s.into());
                continue;
            };
            if !matches!(k, "offset" | "limit") && !allowed.split_whitespace().any(|v| v == k) {
                return Err(format!("Unsupported option for {cmd}: {s}"));
            }
            let v = if matches!(k, "summary" | "reachable" | "details" | "driver" | "load") {
                ""
            } else {
                it.next()
                    .ok_or_else(|| format!("Missing value for {s}"))??
            };
            if v.starts_with("--") {
                return Err(format!("Missing value for {s}"));
            }
            if k == "define" {
                a.defines.push(v.into())
            } else if a.opts.insert(k.into(), v.into()).is_some() {
                return Err(format!("Repeated option {s}"));
            }
        }
        if !(min..=max).contains(&a.pos.len())
            || a.has("driver") && a.has("load")
            || a.has("summary") && a.has("reachable")
            || (a.has("reachable") || a.has("to-bits")) && a.pos.len() != 3
            || cmd == "inspect"
                && (a.has("id") && a.pos.len() > 1 || a.has("scope") && !a.has("id"))
        {
            return Err(HELP.into());
        }
        a.offset = a
            .get("offset")
            .unwrap_or("0")
            .parse()
            .map_err(|_| "Invalid offset")?;
        a.limit = match a.get("limit") {
            Some(s) => s.parse().map_err(|_| "Invalid limit")?,
            None if matches!(
                cmd,
                "search" | "references" | "registers" | "issues" | "diff" | "analyze"
            ) =>
            {
                100
            }
            None => usize::MAX,
        };
        Ok(a)
    }
    // Each independent collection uses the same window. Counts always cover the full query.
    pub fn page<T: serde::Serialize>(
        &self,
        out: &mut Value,
        k: &str,
        items: impl IntoIterator<Item = T>,
    ) {
        let items = items.into_iter();
        let (low, high) = items.size_hint();
        if high == Some(low) {
            self.window(
                out,
                k,
                items.skip(self.offset).take(self.limit).collect(),
                low,
            );
            return;
        }
        let mut rows = vec![];
        let mut count = 0;
        for row in items {
            if count >= self.offset && rows.len() < self.limit {
                rows.push(row)
            }
            count += 1;
        }
        self.window(out, k, rows, count)
    }
    pub fn window<T: serde::Serialize>(
        &self,
        out: &mut Value,
        k: &str,
        rows: Vec<T>,
        count: usize,
    ) {
        let truncated = rows.len() < count;
        out["pages"][k] =
            json!({"total":count,"returned":rows.len(),"offset":self.offset,"truncated":truncated});
        out[k] = json!(rows);
    }
}
