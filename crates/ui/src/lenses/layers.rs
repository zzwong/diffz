use std::cmp::Reverse;
use std::collections::BinaryHeap;

pub(super) fn layers(count: usize, edges: &[(usize, usize)]) -> Option<Vec<Vec<usize>>> {
    const MAX_NODES: usize = 12;
    const MAX_COLUMNS: usize = 4;
    const MAX_PER_COLUMN: usize = 5;

    if count == 0 || count > MAX_NODES {
        return None;
    }

    let mut unique_edges = Vec::with_capacity(edges.len());
    for &(from, to) in edges {
        if from >= count || to >= count || from == to {
            return None;
        }
        unique_edges.push((from, to));
    }
    unique_edges.sort_unstable();
    unique_edges.dedup();

    let mut adjacency = vec![Vec::new(); count];
    let mut indegree = vec![0usize; count];
    for (from, to) in unique_edges {
        adjacency[from].push(to);
        indegree[to] += 1;
    }

    let mut ready = BinaryHeap::new();
    for (node, &degree) in indegree.iter().enumerate() {
        if degree == 0 {
            ready.push(Reverse(node));
        }
    }

    let mut layer_of = vec![0usize; count];
    let mut visited = 0usize;
    while let Some(Reverse(node)) = ready.pop() {
        visited += 1;
        let next_layer = layer_of[node] + 1;
        for &neighbor in &adjacency[node] {
            if layer_of[neighbor] < next_layer {
                layer_of[neighbor] = next_layer;
            }
            indegree[neighbor] -= 1;
            if indegree[neighbor] == 0 {
                ready.push(Reverse(neighbor));
            }
        }
    }

    if visited != count {
        return None;
    }

    let column_count = layer_of.iter().copied().max().unwrap_or(0) + 1;
    if column_count > MAX_COLUMNS {
        return None;
    }

    let mut columns = vec![Vec::new(); column_count];
    for node in 0..count {
        let column = &mut columns[layer_of[node]];
        if column.len() == MAX_PER_COLUMN {
            return None;
        }
        column.push(node);
    }

    Some(columns)
}

#[cfg(test)]
mod tests {
    use super::layers;

    #[test]
    fn empty_graph_is_rejected() {
        assert_eq!(layers(0, &[]), None);
    }

    #[test]
    fn diamond_uses_longest_path_columns() {
        let edges = [(0, 1), (0, 2), (1, 3), (2, 3)];
        assert_eq!(layers(4, &edges), Some(vec![vec![0], vec![1, 2], vec![3]]));
    }

    #[test]
    fn duplicate_edges_produce_no_duplicate_nodes() {
        let edges = [(0, 1), (0, 1), (0, 2), (1, 3), (2, 3), (1, 3)];
        let result = layers(4, &edges).unwrap();
        assert_eq!(result, vec![vec![0], vec![1, 2], vec![3]]);

        let mut nodes: Vec<usize> = result.into_iter().flatten().collect();
        let total = nodes.len();
        nodes.sort_unstable();
        nodes.dedup();
        assert_eq!(nodes.len(), total);
        assert_eq!(nodes, vec![0, 1, 2, 3]);
    }

    #[test]
    fn disconnected_nodes_share_first_column_in_ascending_order() {
        assert_eq!(layers(4, &[(0, 1)]), Some(vec![vec![0, 2, 3], vec![1]]));
    }

    #[test]
    fn ascending_indices_break_column_ties() {
        assert_eq!(
            layers(4, &[(0, 3), (1, 3), (2, 3)]),
            Some(vec![vec![0, 1, 2], vec![3]])
        );
    }

    #[test]
    fn longest_path_wins_over_shorter_path() {
        assert_eq!(
            layers(3, &[(0, 1), (1, 2), (0, 2)]),
            Some(vec![vec![0], vec![1], vec![2]])
        );
    }

    #[test]
    fn invalid_indices_are_rejected() {
        assert_eq!(layers(3, &[(0, 3)]), None);
        assert_eq!(layers(3, &[(3, 0)]), None);
    }

    #[test]
    fn self_links_are_rejected() {
        assert_eq!(layers(1, &[(0, 0)]), None);
        assert_eq!(layers(2, &[(1, 1)]), None);
    }

    #[test]
    fn cycles_are_rejected() {
        assert_eq!(layers(2, &[(0, 1), (1, 0)]), None);
        assert_eq!(layers(3, &[(0, 1), (1, 2), (2, 0)]), None);
    }

    #[test]
    fn node_limit_is_enforced() {
        assert_eq!(layers(13, &[]), None);
    }

    #[test]
    fn twelve_nodes_in_four_columns_is_allowed() {
        let edges = [
            (0, 3),
            (1, 4),
            (2, 5),
            (3, 6),
            (4, 7),
            (5, 8),
            (6, 9),
            (7, 10),
            (8, 11),
        ];
        assert_eq!(
            layers(12, &edges),
            Some(vec![
                vec![0, 1, 2],
                vec![3, 4, 5],
                vec![6, 7, 8],
                vec![9, 10, 11],
            ])
        );
    }

    #[test]
    fn column_limit_is_enforced() {
        assert_eq!(layers(5, &[(0, 1), (1, 2), (2, 3), (3, 4)]), None);
    }

    #[test]
    fn per_column_limit_is_enforced() {
        assert_eq!(layers(5, &[]), Some(vec![vec![0, 1, 2, 3, 4]]));
        assert_eq!(layers(6, &[]), None);
        assert_eq!(layers(12, &[]), None);

        let edges = [(0, 5), (1, 5), (2, 5), (3, 5), (4, 5)];
        assert_eq!(layers(6, &edges), Some(vec![vec![0, 1, 2, 3, 4], vec![5]]));
    }
}
