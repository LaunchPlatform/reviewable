//! Call paths: the callers of one function address, one more hop, and its callees.

use super::CallEdgeKind;
use super::CallPath;
use super::CallSite;
use super::Symbol;
use super::SymbolIndex;
use super::call_sites::caller_symbol_index;

const MAX_DIRECT: usize = 8;
const MAX_GRAND: usize = 3;
const MAX_CHAINS: usize = 16;

impl SymbolIndex {
    /// Callers and callees of the one function named `name`.
    ///
    /// Production graphs call [`Self::call_path_for`]. This entry stays for
    /// tests that a shared display name does not merge two addresses.
    ///
    /// Two functions that share the display name do not share this path. The
    /// chains stay empty until the caller picks one address with
    /// [`Self::call_path_for`]. A caller is a function that contains a call
    /// resolved to that address, or that passes the function by value
    /// (`any(name)`, `module::name`) when that use resolves to the same
    /// address. A different function with the same display name does not.
    #[cfg(test)]
    pub(crate) fn textual_call_path(&self, name: &str) -> CallPath {
        let functions = self.functions_named(name);
        if let [only] = functions.as_slice() {
            return self.call_path_for(&self.symbols[*only].address);
        }
        CallPath {
            target: name.to_owned(),
            address: String::new(),
            chains: Vec::new(),
            callees: Vec::new(),
            truncated: false,
            definitions: functions.len(),
        }
    }

    /// Callers of the symbol at `address`, plus one more hop, and its direct
    /// callees. Edges are the calls that resolved to that address.
    pub(crate) fn call_path_for(&self, address: &str) -> CallPath {
        self.call_path_with_filter(address, |_| true)
    }

    pub(crate) fn production_call_path(&self, path: &CallPath) -> CallPath {
        // A capped list may have dropped production callers behind tests.
        if self.function_index_by_address(&path.address).is_some() {
            return self.call_path_with_filter(&path.address, |id| !self.name_byte_is_test(id));
        }
        path.without_tests()
    }

    fn call_path_with_filter(&self, address: &str, include: impl Fn(usize) -> bool) -> CallPath {
        let Some(target_index) = self.function_index_by_address(address) else {
            return CallPath {
                target: String::new(),
                address: address.to_owned(),
                chains: Vec::new(),
                callees: Vec::new(),
                truncated: false,
                definitions: 0,
            };
        };
        let name = self.symbols[target_index].name.clone();
        let definitions = self.function_count_named(&name);
        let mut chains = Vec::new();
        let mut truncated = false;
        'callers: for (direct_count, caller_index) in self
            .caller_indexes(target_index)
            .iter()
            .copied()
            .filter(|&id| include(id))
            .enumerate()
        {
            if direct_count >= MAX_DIRECT {
                truncated = true;
                break;
            }
            if chains.len() >= MAX_CHAINS {
                truncated = true;
                break;
            }
            let mut kept_grands: Vec<usize> = self
                .caller_indexes(caller_index)
                .iter()
                .copied()
                .filter(|&id| id != caller_index && include(id))
                .take(MAX_GRAND + 1)
                .collect();
            if kept_grands.len() > MAX_GRAND {
                truncated = true;
                kept_grands.truncate(MAX_GRAND);
            }
            if kept_grands.is_empty() {
                chains.push(self.chain(caller_index, &[], Some(target_index)));
                continue;
            }
            for grand in kept_grands {
                if chains.len() >= MAX_CHAINS {
                    truncated = true;
                    break 'callers;
                }
                chains.push(self.chain(caller_index, &[grand], Some(target_index)));
            }
        }
        let callees = self.callee_sites(target_index);
        CallPath {
            target: name,
            address: address.to_owned(),
            chains,
            callees,
            truncated,
            definitions,
        }
    }

    #[cfg(test)]
    fn functions_named(&self, name: &str) -> Vec<usize> {
        if self.indices_fresh() {
            return self
                .by_name
                .get(name)
                .map(|indices| {
                    indices
                        .iter()
                        .copied()
                        .filter(|&index| self.symbols.get(index).is_some_and(Symbol::is_function))
                        .collect()
                })
                .unwrap_or_default();
        }
        self.symbols
            .iter()
            .enumerate()
            .filter(|(_, symbol)| symbol.name == name && symbol.is_function())
            .map(|(index, _)| index)
            .collect()
    }

    fn function_count_named(&self, name: &str) -> usize {
        if self.indices_fresh() {
            return self.by_name.get(name).map_or(0, |indices| {
                indices
                    .iter()
                    .filter(|&&index| self.symbols.get(index).is_some_and(Symbol::is_function))
                    .count()
            });
        }
        self.symbols
            .iter()
            .filter(|symbol| symbol.name == name && symbol.is_function())
            .count()
    }

    /// Functions that call the symbol at `target_index`.
    ///
    /// The project graph includes same-file calls. Reading packed edges
    /// again here would resurrect targets superseded by module resolution.
    fn caller_indexes(&self, target_index: usize) -> &[usize] {
        self.call_graph
            .callers
            .get(&target_index)
            .map_or(&[], Vec::as_slice)
    }

    /// Iterate the already resolved incoming edges, without another source scan.
    pub(crate) fn map_callers(&self, address: &str) -> impl Iterator<Item = CallSite> + '_ {
        self.function_index_by_address(address)
            .into_iter()
            .flat_map(|id| self.caller_indexes(id))
            .map(|&id| self.site_of(id))
    }

    /// Kind of the edge from `from_id` to `to_id`.
    ///
    /// Both ids are symbol addresses (or the legacy `path:line:name` label).
    /// A value pass is [`CallEdgeKind::Value`] only when every recorded site
    /// between those two functions is a value pass. One direct call keeps the
    /// edge direct. A missing site stays direct.
    pub(crate) fn call_edge_kind(&self, from_id: &str, to_id: &str) -> CallEdgeKind {
        let Some(caller) = caller_symbol_index(self, from_id) else {
            return CallEdgeKind::Direct;
        };
        let Some(target) = caller_symbol_index(self, to_id) else {
            return CallEdgeKind::Direct;
        };
        self.call_graph
            .edge_kinds
            .get(&(caller, target))
            .copied()
            .unwrap_or(CallEdgeKind::Direct)
    }

    fn callee_sites(&self, origin_index: usize) -> Vec<CallSite> {
        self.call_graph
            .callees
            .get(&origin_index)
            .into_iter()
            .flatten()
            .map(|&index| self.site_of(index))
            .collect()
    }
}

impl SymbolIndex {
    fn chain(&self, caller: usize, grands: &[usize], target: Option<usize>) -> Vec<CallSite> {
        let mut sites = Vec::new();
        for &grand in grands {
            sites.push(self.site_of(grand));
        }
        sites.push(self.site_of(caller));
        if let Some(target) = target {
            sites.push(self.site_of(target));
        }
        sites
    }

    fn site_of(&self, symbol_index: usize) -> CallSite {
        let symbol = &self.symbols[symbol_index];
        CallSite {
            name: symbol.name.clone(),
            path: symbol.path.clone(),
            line: symbol.start_line,
            address: symbol.address.clone(),
            test: self.name_byte_is_test(symbol_index),
        }
    }
}
