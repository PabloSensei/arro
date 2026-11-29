//! Search Everywhere: classes, files, symbols and actions behind one field.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::files::rank_files;
use crate::fuzzy::{MatchKind, NameMatcher, Ranked, rank};
use crate::symbols::{SymbolIndex, SymbolMatch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    All,
    Classes,
    Files,
    Symbols,
    Actions,
}

/// An action as Find Action shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionItem {
    pub id: &'static str,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    File(PathBuf),
    Symbol(SymbolMatch),
    Action(&'static str),
}

/// One section of the popup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub tab: Tab,
    pub items: Vec<Ranked<Found>>,
}

pub struct Sources<'a> {
    pub root: &'a Path,
    pub files: &'a [PathBuf],
    pub symbols: &'a SymbolIndex,
    pub actions: &'a [ActionItem],
}

/// Groups in the order of the All tab, empty ones left out. `limit` applies per group.
pub fn search_everywhere(pattern: &str, tab: Tab, sources: &Sources, limit: usize) -> Vec<Group> {
    if pattern.trim().is_empty() {
        return Vec::new();
    }
    if tab == Tab::All {
        // A class shown under Classes takes its file out of Files: the All tab does not
        // repeat the file of a class the user already sees.
        let classes = search_tab(pattern, Tab::Classes, sources, limit);
        let class_files: HashSet<&Path> = classes
            .iter()
            .filter_map(|ranked| match &ranked.item {
                Found::Symbol(symbol) => Some(symbol.path.as_path()),
                _ => None,
            })
            .collect();
        let files = search_tab(pattern, Tab::Files, sources, limit)
            .into_iter()
            .filter(|ranked| match &ranked.item {
                Found::File(path) => !class_files.contains(path.as_path()),
                _ => true,
            })
            .collect();
        let mut groups = vec![
            Group {
                tab: Tab::Classes,
                items: classes,
            },
            Group {
                tab: Tab::Files,
                items: files,
            },
            Group {
                tab: Tab::Symbols,
                items: search_tab(pattern, Tab::Symbols, sources, limit),
            },
            Group {
                tab: Tab::Actions,
                items: search_tab(pattern, Tab::Actions, sources, limit),
            },
        ];
        groups.retain(|group| !group.items.is_empty());
        return groups;
    }
    let tabs: &[Tab] = match tab {
        Tab::All => unreachable!("the All tab is answered above"),
        Tab::Classes => &[Tab::Classes],
        Tab::Files => &[Tab::Files],
        Tab::Symbols => &[Tab::Symbols],
        Tab::Actions => &[Tab::Actions],
    };
    tabs.iter()
        .map(|&tab| Group {
            tab,
            items: search_tab(pattern, tab, sources, limit),
        })
        .filter(|group| !group.items.is_empty())
        .collect()
}

fn search_tab(pattern: &str, tab: Tab, sources: &Sources, limit: usize) -> Vec<Ranked<Found>> {
    let symbols = |wanted: fn(&lang_api::Symbol) -> bool| {
        sources
            .symbols
            .search(pattern, wanted, limit)
            .into_iter()
            .map(|ranked| Ranked {
                item: Found::Symbol(ranked.item),
                score: ranked.score,
                kind: ranked.kind,
            })
            .collect()
    };
    match tab {
        Tab::All => Vec::new(),
        Tab::Classes => symbols(|symbol| symbol.kind.is_type()),
        Tab::Symbols => symbols(|symbol| !symbol.kind.is_type()),
        Tab::Files => {
            let files = sources.files.iter().map(PathBuf::as_path);
            rank_files(pattern, sources.root, files, limit)
                .into_iter()
                .map(|ranked| Ranked {
                    item: Found::File(ranked.item),
                    score: ranked.score,
                    kind: ranked.kind,
                })
                .collect()
        }
        Tab::Actions => {
            let mut matcher = NameMatcher::new();
            // Letters scattered over several words, as `owner` over `Soft-Wrap in This
            // Editor`, are no match of an action: it reads words and their beginnings.
            let actions = sources.actions.iter();
            let count = sources.actions.len();
            rank(
                &mut matcher,
                pattern,
                actions,
                |action| &action.title,
                count,
            )
            .into_iter()
            .filter(|ranked| {
                ranked.kind != MatchKind::Scattered
                    || matcher.scattered_in_one_word(&ranked.item.title)
            })
            .take(limit)
            .map(|ranked| Ranked {
                item: Found::Action(ranked.item.id),
                score: ranked.score,
                kind: ranked.kind,
            })
            .collect()
        }
    }
}
