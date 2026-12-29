//! What a conversion could not keep: each reader counts what it leaves out, and the apps say it.

use crate::doc::xml::attr;
use roxmltree::Node;
use std::fmt;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lost {
    /// Charts that are not in the result.
    pub charts: usize,
    /// Equations left out, or of which only the characters were kept.
    pub equations: usize,
    /// The PDF has no text at all: its pages are pictures in the result too.
    pub scan: bool,
}

/// Parts of an equation whose place or sign says something: a fraction, a power, a root…
const LAYOUT: &[&str] = &[
    "acc", "bar", "borderBox", "d", "eqArr", "f", "groupChr", "limLow", "limUpp", "m", "nary", "phant", "rad", "sPre", "sSub", "sSubSup", "sSup",
];

impl Lost {
    pub fn is_empty(&self) -> bool {
        *self == Lost::default()
    }

    /// The charts and the equations of an element that is left out. A text box is read on its own.
    pub(crate) fn skip(&mut self, n: Node) {
        for c in n.descendants() {
            let count = match c.tag_name().name() {
                "chart" if attr(c, "id").is_some() => &mut self.charts,
                "oMath" => &mut self.equations,
                _ => continue,
            };
            if !c.ancestors().take_while(|a| *a != n).any(|a| a.tag_name().name() == "txbxContent") {
                *count += 1;
            }
        }
    }

    /// An equation written as a line of characters, which is enough for `x = 2`.
    pub(crate) fn flatten(&mut self, n: Node) {
        let equations = n.descendants().filter(|n| n.tag_name().name() == "oMath");
        self.equations += equations.filter(|e| e.descendants().any(|n| LAYOUT.contains(&n.tag_name().name()))).count();
    }
}

/// In English; the apps have their own words.
impl fmt::Display for Lost {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mut said = Vec::new();
        match self.charts {
            0 => {}
            1 => said.push("1 chart was left out".to_string()),
            n => said.push(format!("{n} charts were left out")),
        }
        match self.equations {
            0 => {}
            1 => said.push("1 equation was not kept as it was".to_string()),
            n => said.push(format!("{n} equations were not kept as they were")),
        }
        if self.scan {
            said.push("this PDF is a scan: its text cannot be edited".to_string());
        }
        f.write_str(&said.join("; "))
    }
}
