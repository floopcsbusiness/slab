//! What changed, shown the first time the window opens after an update. The words come from CHANGELOG.md.
use super::kit::*;
use super::update::version;
use super::*;

const ALL: &str = include_str!("../../../../CHANGELOG.md");
const OWN: &str = env!("CARGO_PKG_VERSION");

struct Part {
    version: &'static str,
    /// What it is, and what one can do with it.
    items: Vec<(&'static str, &'static str)>,
}

fn parts(all: &'static str) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    for l in all.lines() {
        if let Some(v) = l.strip_prefix("## ") {
            parts.push(Part { version: v.trim(), items: Vec::new() });
        } else if let (Some(p), Some(i)) = (parts.last_mut(), l.strip_prefix("- **").and_then(|l| l.split_once(".** "))) {
            p.items.push(i);
        }
    }
    parts
}

/// Everything after the version `seen`, up to this one. Versions before 1.7.0 did not note what was seen, and then it is only this one.
fn since(all: &'static str, seen: &str, own: &str) -> Vec<Part> {
    let (seen, own) = (version(seen), version(own));
    parts(all).into_iter().filter(|p| version(p.version).is_some_and(|v| Some(v) == own && seen < own || seen.is_some_and(|s| s < v) && Some(v) <= own)).collect()
}

impl App {
    pub fn news(&mut self, ctx: &Context) {
        let g = &mut self.set.general;
        if !g.welcomed {
            // Everything is new to someone who just started.
            g.seen = OWN.into();
            return;
        }
        let again = self.options.news;
        if !again && g.seen == OWN {
            return;
        }
        let new = since(ALL, if again { "" } else { &g.seen }, OWN);
        let mut done = new.is_empty();
        if !done {
            let open = dialog(ctx, "news", 480.0, |ui| {
                text(ui, "What is new", 24.0, pal().ink);
                text(ui, &format!("You have SLAB {OWN}."), 12.0, pal().soft);
                ui.add_space(10.0);
                ScrollArea::vertical().max_height((ctx.content_rect().height() - 260.0).max(120.0)).show(ui, |ui| {
                    ui.set_width(462.0);
                    for p in &new {
                        if new.len() > 1 {
                            heading(ui, p.version);
                        }
                        for (what, how) in &p.items {
                            text(ui, what, 14.5, pal().ink);
                            text(ui, how, 13.0, pal().soft);
                            ui.add_space(10.0);
                        }
                    }
                });
                ui.add_space(8.0);
                done = ui.add(Push::new("Got it").strong()).clicked();
            });
            done |= open.is_none();
        }
        if done {
            self.options.news = false;
            self.set.general.seen = OWN.into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stops a release that forgot to say what is new.
    #[test]
    fn this_version_says_what_is_new() {
        let own = since(ALL, "", OWN);
        assert!(own.len() == 1 && !own[0].items.is_empty(), "CHANGELOG.md has nothing for {OWN}");
        for p in parts(ALL) {
            assert!(version(p.version).is_some(), "{}", p.version);
        }
        let lines = ALL.lines().filter(|l| l.starts_with(['-', '*', ' '])).count();
        assert_eq!(parts(ALL).iter().map(|p| p.items.len()).sum::<usize>(), lines, "a line is not `- **What it is.** What one can do.`");
    }

    #[test]
    fn only_what_was_not_seen() {
        const SOME: &str = "# Words\n\n## 1.10.0\n- **D.** d\n## 1.9.0\n- **C.** c\n- **B.** b\n\n## 1.8.0\n- **A.** a\n";
        let v = |seen, own| since(SOME, seen, own).iter().map(|p| p.version).collect::<Vec<_>>();
        assert_eq!(v("1.8.0", "1.10.0"), ["1.10.0", "1.9.0"]);
        assert_eq!(v("1.8.0", "1.9.0"), ["1.9.0"]);
        assert_eq!(v("", "1.9.0"), ["1.9.0"]);
        assert!(v("1.10.0", "1.10.0").is_empty() && v("1.10.0", "1.9.0").is_empty() && v("1.10.0", "1.11.0").is_empty());
        assert_eq!(since(SOME, "", "1.9.0")[0].items, [("C", "c"), ("B", "b")]);
    }
}
