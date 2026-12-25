//! 树构建与选中模型（本应用的核心规则）。
//!
//! - 只展示候选文件；非候选文件（如 p/b.txt）从不出现在树中。
//! - 目录节点仅是路径聚合：其字节 = 后代候选文件之和；其选中态由后代决定。
//! - `has_kept_sibling`：该目录下存在扫描范围内但未入选的真实文件，
//!   意味着删完候选后该目录不会是空的 —— 只能删候选文件、不能删该目录。
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use crate::scan::Candidate;

#[derive(Debug, Clone)]
pub struct Node {
    pub id: usize,
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub file_count: usize,
    pub kept_count: usize,
    pub children: Vec<Node>,
    /// 叶子文件才有意义：候选文件（可清理）。
    pub candidate_idx: Option<usize>,
}

impl Node {
    fn is_leaf_file(&self) -> bool {
        !self.is_dir
    }
}


pub fn build(candidates: &[Candidate], kept_map: &BTreeMap<PathBuf, usize>, scan_roots: &[PathBuf]) -> Vec<Node> {
    // kept_map: 父目录 -> 该目录下非候选文件数（仅用于 has_kept 判定与徽标）
    // 用路径索引 + 扁平 arena 构建，避免逐项线性查找兄弟节点（大扫描时为 O(n^2)）。
    let mut arena: Vec<Option<Node>> = Vec::new();
    let mut children: Vec<Vec<usize>> = Vec::new();
    let mut root_indices: Vec<usize> = Vec::new();
    let mut dir_map: HashMap<PathBuf, usize> = HashMap::new();
    let mut file_seen: HashSet<PathBuf> = HashSet::new();

    for (idx, cand) in candidates.iter().enumerate() {
        let p = &cand.path;
        let parent = p.parent().map(|x| x.to_path_buf()).unwrap_or_default();
        // 顶层 = 命中的扫描根（最长前缀），避免整棵树只剩 "/" 一个根；
        // 未命中扫描根的候选（测试夹具等）回退到父链顶层。
        let comps: Vec<PathBuf> = match scan_roots
            .iter()
            .filter(|r| parent.starts_with(r.as_path()))
            .max_by_key(|r| r.components().count())
        {
            Some(root) => ancestors_from(root, &parent),
            None => ancestors_inclusive(&parent),
        };
        if comps.is_empty() {
            continue;
        }
        let mut parent_idx: Option<usize> = None;
        for anc in comps {
            if let Some(&existing) = dir_map.get(&anc) {
                parent_idx = Some(existing);
                continue;
            }
            let node_idx = arena.len();
            arena.push(Some(Node {
                id: 0,
                path: anc.clone(),
                name: anc
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| anc.display().to_string()),
                is_dir: true,
                size: 0,
                file_count: 0,
                kept_count: 0,
                children: Vec::new(),
                candidate_idx: None,
            }));
            children.push(Vec::new());
            if let Some(pidx) = parent_idx {
                children[pidx].push(node_idx);
            } else {
                root_indices.push(node_idx);
            }
            dir_map.insert(anc, node_idx);
            parent_idx = Some(node_idx);
        }
        if !file_seen.insert(p.clone()) {
            continue;
        }
        let node_idx = arena.len();
        arena.push(Some(Node {
            id: 0,
            path: p.clone(),
            name: p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| p.display().to_string()),
            is_dir: false,
            size: cand.size,
            file_count: 1,
            kept_count: 0,
            children: Vec::new(),
            candidate_idx: Some(idx),
        }));
        children.push(Vec::new());
        if let Some(pidx) = parent_idx {
            children[pidx].push(node_idx);
        } else {
            root_indices.push(node_idx);
        }
    }

    fn materialize(idx: usize, arena: &mut [Option<Node>], children: &[Vec<usize>]) -> Node {
        let mut node = arena[idx].take().expect("tree arena node");
        node.children = children[idx]
            .iter()
            .map(|&c| materialize(c, arena, children))
            .collect();
        node
    }
    let mut roots_vec: Vec<Node> = root_indices
        .iter()
        .map(|&idx| materialize(idx, &mut arena, &children))
        .collect();

    // 递归聚合 size / file_count / kept_count，并排序（目录在前、大小降序）
    fn aggregate(node: &mut Node, kept_map: &BTreeMap<PathBuf, usize>) {
        if node.is_leaf_file() {
            return;
        }
        node.children.sort_by(|a, b| {
            b.is_dir.cmp(&a.is_dir).then(b.size.cmp(&a.size)).then(a.name.cmp(&b.name))
        });
        let mut size = 0u64;
        let mut cnt = 0usize;
        for c in &mut node.children {
            aggregate(c, kept_map);
            size += c.size;
            cnt += c.file_count;
        }
        node.size = size;
        node.file_count = cnt;
        node.kept_count = kept_map.get(&node.path).copied().unwrap_or(0)
            + node.children.iter().map(|c| c.kept_count).sum::<usize>();
    }
    for r in &mut roots_vec {
        aggregate(r, kept_map);
    }
    roots_vec.sort_by(|a, b| b.size.cmp(&a.size).then(a.name.cmp(&b.name)));
    // 分配稳定唯一 id（展开/勾选以此为键）
    fn assign_ids(nodes: &mut [Node], next: &mut usize) {
        for n in nodes.iter_mut() {
            *next += 1;
            n.id = *next;
            let kids = &mut n.children;
            assign_ids(kids, next);
        }
    }
    let mut next = 0usize;
    assign_ids(&mut roots_vec, &mut next);

    roots_vec
}

fn ancestors_from(root: &Path, dir: &Path) -> Vec<PathBuf> {
    let mut parts = vec![root.to_path_buf()];
    if let Ok(rel) = dir.strip_prefix(root) {
        let mut cur = root.to_path_buf();
        for c in rel.components() {
            if let Component::Normal(s) = c {
                cur.push(s);
                parts.push(cur.clone());
            }
        }
    }
    parts
}

fn ancestors_inclusive(dir: &Path) -> Vec<PathBuf> {
    let mut parts: Vec<PathBuf> = Vec::new();
    let mut cur = PathBuf::new();
    let mut has_root = false;
    for c in dir.components() {
        match c {
            Component::Prefix(p) => cur.push(p.as_os_str()),
            Component::RootDir => {
                cur.push(std::path::MAIN_SEPARATOR.to_string());
                has_root = true;
            }
            Component::Normal(s) => cur.push(s),
            _ => {}
        }
        if has_root || !cur.as_os_str().is_empty() {
            parts.push(cur.clone());
        }
    }
    if parts.is_empty() {
        parts.push(dir.to_path_buf());
    }
    parts
}

#[derive(Debug, Clone)]
pub struct FlatRow {
    pub id: usize,
    pub depth: usize,
    pub node_path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub file_count: usize,
    pub kept_count: usize,
    pub has_child: bool,
    pub candidate_idx: Option<usize>,
    pub check_state: CheckState,
}

/// 一次遍历同时计算可见行与三态勾选状态（O(n)），避免渲染时逐行 find_node。
pub fn flatten_with_selection(
    roots: &[Node],
    expanded: &HashSet<usize>,
    sel: &Selection,
) -> Vec<FlatRow> {
    let mut out = Vec::new();
    fn rec(
        node: &Node,
        depth: usize,
        expanded: &HashSet<usize>,
        sel: &Selection,
        out: &mut Vec<FlatRow>,
        emit: bool,
    ) -> (usize, usize) {
        if !node.is_dir {
            let is_cand = node.candidate_idx.is_some();
            let selected = is_cand && sel.contains(&node.path);
            if emit {
                out.push(FlatRow {
                    id: node.id,
                    depth,
                    node_path: node.path.clone(),
                    name: node.name.clone(),
                    is_dir: false,
                    size: node.size,
                    file_count: node.file_count,
                    kept_count: node.kept_count,
                    has_child: false,
                    candidate_idx: node.candidate_idx,
                    check_state: if selected { CheckState::All } else { CheckState::None },
                });
            }
            return (if is_cand { 1 } else { 0 }, if selected { 1 } else { 0 });
        }
        let row_idx = if emit {
            let i = out.len();
            out.push(FlatRow {
                id: node.id,
                depth,
                node_path: node.path.clone(),
                name: node.name.clone(),
                is_dir: true,
                size: node.size,
                file_count: node.file_count,
                kept_count: node.kept_count,
                has_child: !node.children.is_empty(),
                candidate_idx: None,
                check_state: CheckState::None,
            });
            Some(i)
        } else {
            None
        };
        let mut total = 0usize;
        let mut hit = 0usize;
        let child_emit = emit && expanded.contains(&node.id);
        for c in &node.children {
            let (t, h) = rec(c, depth + 1, expanded, sel, out, child_emit);
            total += t;
            hit += h;
        }
        if let Some(i) = row_idx {
            out[i].check_state = if total == 0 || hit == 0 {
                CheckState::None
            } else if hit == total {
                CheckState::All
            } else {
                CheckState::Partial
            };
        }
        (total, hit)
    }
    for r in roots {
        rec(r, 0, expanded, sel, &mut out, true);
    }
    out
}

#[cfg(test)]
pub fn flatten(roots: &[Node], expanded: &HashSet<usize>) -> Vec<FlatRow> {
    flatten_with_selection(roots, expanded, &Selection::new())
}

pub fn collect_dir_ids(roots: &[Node]) -> Vec<usize> {
    let mut out = Vec::new();
    fn rec(n: &Node, out: &mut Vec<usize>) {
        if n.is_dir {
            out.push(n.id);
            for c in &n.children {
                rec(c, out);
            }
        }
    }
    for r in roots {
        rec(r, &mut out);
    }
    out
}

pub fn expanded_paths(roots: &[Node], expanded: &HashSet<usize>) -> HashSet<PathBuf> {
    let mut out = HashSet::new();
    fn rec(n: &Node, expanded: &HashSet<usize>, out: &mut HashSet<PathBuf>) {
        if n.is_dir && expanded.contains(&n.id) {
            out.insert(n.path.clone());
        }
        for c in &n.children {
            rec(c, expanded, out);
        }
    }
    for r in roots {
        rec(r, expanded, &mut out);
    }
    out
}

pub fn ids_for_paths(roots: &[Node], paths: &HashSet<PathBuf>) -> HashSet<usize> {
    let mut out = HashSet::new();
    fn rec(n: &Node, paths: &HashSet<PathBuf>, out: &mut HashSet<usize>) {
        if n.is_dir && paths.contains(&n.path) {
            out.insert(n.id);
        }
        for c in &n.children {
            rec(c, paths, out);
        }
    }
    for r in roots {
        rec(r, paths, &mut out);
    }
    out
}

pub fn all_leaf_paths(roots: &[Node]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for r in roots {
        collect_leaf_paths(r, &mut out);
    }
    out
}

/// 选中集合以叶子文件路径为准。勾选父目录 => 其全部后代候选文件入集；
/// 取消父目录 => 全部后代候选文件出集。目录本身不存「选中文件」。
pub type Selection = std::collections::HashSet<PathBuf>;

pub fn collect_leaf_paths(node: &Node, out: &mut Vec<PathBuf>) {
    if !node.is_dir {
        if node.candidate_idx.is_some() {
            out.push(node.path.clone());
        }
        return;
    }
    for c in &node.children {
        collect_leaf_paths(c, out);
    }
}

pub fn find_node(roots: &[Node], id: usize) -> Option<&Node> {
    fn rec(n: &Node, id: usize) -> Option<&Node> {
        if n.id == id {
            return Some(n);
        }
        for c in &n.children {
            if let Some(x) = rec(c, id) {
                return Some(x);
            }
        }
        None
    }
    roots.iter().find_map(|r| rec(r, id))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CheckState {
    All,
    None,
    Partial,
}

pub fn check_state(node: &Node, sel: &Selection) -> CheckState {
    let mut leaves = Vec::new();
    collect_leaf_paths(node, &mut leaves);
    if leaves.is_empty() {
        return CheckState::None;
    }
    let hit = leaves.iter().filter(|p| sel.contains(*p)).count();
    if hit == 0 {
        CheckState::None
    } else if hit == leaves.len() {
        CheckState::All
    } else {
        CheckState::Partial
    }
}

pub fn toggle_node(roots: &[Node], id: usize, sel: &mut Selection) {
    let node = match find_node(roots, id) {
        Some(n) => n,
        None => return,
    };
    let mut leaves = Vec::new();
    collect_leaf_paths(node, &mut leaves);
    let state = check_state(node, sel);
    if state == CheckState::All {
        for p in leaves {
            sel.remove(&p);
        }
    } else {
        for p in leaves {
            sel.insert(p);
        }
    }
}

pub fn selected_bytes(roots: &[Node], sel: &Selection) -> u64 {
    fn rec(n: &Node, sel: &Selection) -> u64 {
        if !n.is_dir {
            return if sel.contains(&n.path) { n.size } else { 0 };
        }
        n.children.iter().map(|c| rec(c, sel)).sum()
    }
    roots.iter().map(|r| rec(r, sel)).sum()
}
