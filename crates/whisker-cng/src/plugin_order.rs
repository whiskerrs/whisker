//! The order in which plugins run.
use anyhow::{Result, anyhow, bail};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

pub(crate) struct Order<'a> {
    pub name: &'a str,
    pub after: Vec<&'a str>,
    pub before: Vec<&'a str>,
}

/// For each plugin, the plugins that must run after it and how many must run before it.
struct Graph {
    successors: HashMap<usize, Vec<usize>>,
    in_degree: Vec<usize>,
}

fn graph(plugins: &[Order<'_>]) -> Result<Graph> {
    let mut name_to_idx: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, p) in plugins.iter().enumerate() {
        if name_to_idx.insert(p.name, i).is_some() {
            bail!("two plugins registered with the same name `{}`", p.name);
        }
    }

    // `X.after(Y)` and `Y.before(X)` both produce the edge `Y → X`.
    let mut succ: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut in_degree: Vec<usize> = vec![0; plugins.len()];

    let resolve = |this_name: &str, target_name: &str, kind: &str| -> Result<usize> {
        name_to_idx.get(target_name).copied().ok_or_else(|| {
            anyhow!(
                "plugin `{this_name}` declares {kind}(`{target_name}`), \
                 but no plugin with that name is registered"
            )
        })
    };

    for (i, p) in plugins.iter().enumerate() {
        for after_name in p.after.iter().copied() {
            let j = resolve(p.name, after_name, "after")?;
            if j == i {
                bail!("plugin `{}` lists itself in after()", p.name);
            }
            succ.entry(j).or_default().push(i);
            in_degree[i] += 1;
        }
        for before_name in p.before.iter().copied() {
            let j = resolve(p.name, before_name, "before")?;
            if j == i {
                bail!("plugin `{}` lists itself in before()", p.name);
            }
            succ.entry(i).or_default().push(j);
            in_degree[j] += 1;
        }
    }

    Ok(Graph {
        successors: succ,
        in_degree,
    })
}

/// Kahn's algorithm with deterministic ordering: ties between
/// candidates are broken alphabetically by plugin name so the same
/// `(plugins, Config)` pair always produces the same execution
/// order. The fingerprint path downstream depends on this.
pub(crate) fn sort(plugins: &[Order<'_>]) -> Result<Vec<usize>> {
    let Graph {
        successors: succ,
        mut in_degree,
    } = graph(plugins)?;
    let mut queue: VecDeque<usize> = VecDeque::new();
    let mut candidates: Vec<usize> = (0..plugins.len()).filter(|&i| in_degree[i] == 0).collect();
    candidates.sort_by_key(|&i| plugins[i].name);
    queue.extend(candidates);

    let mut order = Vec::with_capacity(plugins.len());
    while let Some(i) = queue.pop_front() {
        order.push(i);
        if let Some(succs) = succ.get(&i) {
            let mut newly_ready: Vec<usize> = Vec::new();
            for &j in succs {
                in_degree[j] -= 1;
                if in_degree[j] == 0 {
                    newly_ready.push(j);
                }
            }
            newly_ready.sort_by_key(|&j| plugins[j].name);
            queue.extend(newly_ready);
        }
    }

    check_complete(plugins, &order)?;
    Ok(order)
}

/// Plugins that `named` does not list by name, then those it lists in its order. A plugin
/// waits only for what its `after` and `before` constraints require.
pub(crate) fn sort_by_naming<'a>(
    plugins: &[Order<'a>],
    named: impl Iterator<Item = &'a str>,
) -> Result<Vec<usize>> {
    let Graph {
        successors,
        mut in_degree,
    } = graph(plugins)?;
    let positions: HashMap<&str, usize> = named.zip(1..).collect();
    let rank = |index: usize| {
        let name = plugins[index].name;
        (positions.get(name).copied().unwrap_or(0), name, index)
    };
    let mut ready: BTreeSet<_> = (0..plugins.len())
        .filter(|&index| in_degree[index] == 0)
        .map(rank)
        .collect();
    let mut order = Vec::with_capacity(plugins.len());
    while let Some((_, _, index)) = ready.pop_first() {
        order.push(index);
        for &next in successors.get(&index).into_iter().flatten() {
            in_degree[next] -= 1;
            if in_degree[next] == 0 {
                ready.insert(rank(next));
            }
        }
    }
    check_complete(plugins, &order)?;
    Ok(order)
}

fn check_complete(plugins: &[Order<'_>], order: &[usize]) -> Result<()> {
    if order.len() != plugins.len() {
        let unfinished: Vec<&str> = (0..plugins.len())
            .filter(|i| !order.contains(i))
            .map(|i| plugins[i].name)
            .collect();
        bail!("plugin ordering cycle involving: {}", unfinished.join(", "));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn order(plugins: &[(&str, &[&str], &[&str])], named: &[&str]) -> Vec<String> {
        let plugins: Vec<_> = plugins
            .iter()
            .map(|(name, after, before)| Order {
                name,
                after: after.to_vec(),
                before: before.to_vec(),
            })
            .collect();
        sort_by_naming(&plugins, named.iter().copied())
            .unwrap()
            .into_iter()
            .map(|index| plugins[index].name.to_owned())
            .collect()
    }

    #[test]
    fn named_plugins_run_last_in_the_order_they_are_named() {
        let plugins: [(&str, &[&str], &[&str]); 4] = [
            ("d", &[], &[]),
            ("a", &[], &[]),
            ("c", &[], &[]),
            ("b", &[], &[]),
        ];
        assert_eq!(order(&plugins, &["c", "a"]), ["b", "d", "c", "a"]);
    }

    #[test]
    fn a_constraint_moves_only_the_plugin_that_has_it() {
        let plugins: [(&str, &[&str], &[&str]); 3] =
            [("a", &[], &[]), ("b", &["a"], &[]), ("c", &[], &[])];
        assert_eq!(order(&plugins, &[]), ["a", "b", "c"]);
        assert_eq!(order(&plugins, &["b", "a"]), ["c", "a", "b"]);
        assert_eq!(order(&plugins, &["a"]), ["c", "a", "b"]);
        let before: [(&str, &[&str], &[&str]); 3] =
            [("a", &[], &[]), ("b", &[], &[]), ("c", &[], &["a"])];
        assert_eq!(order(&before, &[]), ["b", "c", "a"]);
    }
}
