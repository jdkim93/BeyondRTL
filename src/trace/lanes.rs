//! Primitive data paths. Check the current project schema before
//! interpreting imported spans. Missing or edited metadata widens the relation.
use crate::{
    audit::Transfer,
    model::{Definition, Kind, Port},
};
use std::collections::BTreeMap;

pub(super) struct Lanes<'a> {
    ty: &'a str,
    inputs: &'static [&'static str],
    output: &'static str,
    widths: BTreeMap<&'a str, usize>,
}

pub(super) enum Mapping {
    All,
    Disjoint,
    Parallel(Transfer),
    Ranges(Vec<Transfer>),
}

impl<'a> Lanes<'a> {
    pub(super) fn new(d: &'a Definition) -> Option<Self> {
        let ty = d.rtl_type.as_deref()?;
        let (inputs, output): (&'static [&str], _) = match (d.kind, ty) {
            (
                Kind::Combi,
                "$and" | "$or" | "$xor" | "$xnor" | "$mux" | "$bweqx" | "$add" | "$sub" | "$mul",
            ) => (&["A", "B"], "Y"),
            (Kind::Combi, "$bwmux") => (&["A", "B", "S"], "Y"),
            (
                Kind::Combi,
                "$tribuf" | "$buf" | "$not" | "$pos" | "$neg" | "$shl" | "$sshl" | "$shr" | "$sshr",
            ) => (&["A"], "Y"),
            (
                Kind::Sequential,
                "$dff" | "$dffe" | "$adff" | "$adffe" | "$sdff" | "$sdffe" | "$sdffce" | "$dlatch"
                | "$adlatch",
            ) => (&["D"], "Q"),
            (Kind::Sequential, "$dffsr" | "$dffsre" | "$dlatchsr") => (&["D", "SET", "CLR"], "Q"),
            (Kind::Sequential, "$sr") => (&["SET", "CLR"], "Q"),
            (Kind::Sequential, "$aldff" | "$aldffe") => (&["D", "AD"], "Q"),
            _ => return None,
        };
        let mut widths = BTreeMap::new();
        for p in &d.ports {
            let (name, lo) = p.rtl_span.as_ref()?;
            if p.output != (name == output) {
                return None;
            }
            let width = widths.entry(name.as_str()).or_insert(0usize);
            if *lo != *width {
                return None;
            }
            *width = width.checked_add(usize::from(p.width))?;
        }
        Some(Self {
            ty,
            inputs,
            output,
            widths,
        })
    }

    pub(super) fn mapping(&self, a: &Port, b: &Port) -> Mapping {
        let (Some((name, lo)), Some((target, offset))) = (&a.rtl_span, &b.rtl_span) else {
            return Mapping::All;
        };
        if !self.inputs.contains(&name.as_str())
            || target != self.output
            || self.widths.get(name.as_str()) != self.widths.get(self.output)
        {
            return Mapping::All;
        }
        // Equal-width sums/products have no high-to-low carry. For shifts,
        // the B control can affect all lanes. Only prune impossible directions
        // on A, never infer a constant shift count from a stale RTL import.
        let right = matches!(self.ty, "$shr" | "$sshr");
        if right
            || matches!(
                self.ty,
                "$shl" | "$sshl" | "$add" | "$sub" | "$neg" | "$mul"
            )
        {
            let mut ranges = Vec::new();
            for i in 0..a.width {
                let bit = lo + usize::from(i);
                let end = offset + usize::from(b.width);
                let (first, last) = if right {
                    (*offset, end.min(bit + 1))
                } else {
                    ((*offset).max(bit), end)
                };
                if first < last {
                    ranges.push(Transfer {
                        start: [i, (first - offset) as u16],
                        width: [1, (last - first) as u16],
                        parallel: false,
                    });
                }
            }
            return Mapping::Ranges(ranges);
        }
        let start = (*lo).max(*offset);
        let end = (lo + usize::from(a.width)).min(offset + usize::from(b.width));
        if start >= end {
            return Mapping::Disjoint;
        }
        Mapping::Parallel(Transfer {
            start: [(start - lo) as u16, (start - offset) as u16],
            width: [(end - start) as u16; 2],
            parallel: true,
        })
    }
}
