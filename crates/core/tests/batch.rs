//! まとめた構造変更（`Document::remove_subtrees`・`insert_subtrees`・`move_subtrees`）。
//! 1個ずつ行った結果と同じになること、取り消すと元とビット単位で同じになること、断ると文書が
//! 変わらないこと。乱数の文書は種を固定してある。

use std::sync::Arc;

use glam::{Affine3A, Quat, Vec3};

use model_reviewer_core::doc::{Cut, DocError, Document, Moved, NodeKey, Place};
use model_reviewer_core::math::Aabb;
use model_reviewer_core::scene::{
    Draw, Model, ModelStats, Node, NodeId, PrimId, Primitive, SceneRead,
};
use model_reviewer_core::texture::Textures;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn unit(&mut self) -> f32 {
        (self.next() % 10_000) as f32 / 10_000.0
    }
}

fn prim(min: f32, max: f32) -> Primitive {
    Primitive {
        vertices: Vec::new(),
        indices: Vec::new(),
        local_aabb: Aabb {
            min: Vec3::splat(min),
            max: Vec3::splat(max),
        },
        has_normals: true,
    }
}

/// 行きがけ順の (親, local, 描く形状) から、読み込みと同じ計算で文書を作る。
fn build(specs: &[(Option<usize>, Affine3A, Vec<u32>)]) -> Document {
    let prims = vec![prim(-1.0, 1.0), prim(0.0, 0.5)];
    let count = specs.len();
    let mut ends: Vec<u32> = (1..=count as u32).collect();
    for index in (0..count).rev() {
        if let Some(parent) = specs[index].0 {
            ends[parent] = ends[parent].max(ends[index]);
        }
    }
    let mut nodes: Vec<Node> = Vec::with_capacity(count);
    let mut draws = Vec::new();
    for (index, (parent, local, shapes)) in specs.iter().enumerate() {
        let (parent_world, depth) = match parent {
            Some(parent) => (nodes[*parent].world, nodes[*parent].depth + 1),
            None => (Affine3A::IDENTITY, 0),
        };
        let world = parent_world * *local;
        let start = draws.len() as u32;
        let mut aabb = Aabb::empty();
        for &shape in shapes {
            draws.push(Draw {
                prim: PrimId(shape),
                base_color: [0.1 * index as f32, 0.5, 0.5, 1.0],
                tex: None,
            });
            aabb = aabb.union(prims[shape as usize].local_aabb.transformed(&world));
        }
        nodes.push(Node {
            name: format!("部品{index}"),
            gltf_index: index as u32,
            parent: parent.map(|parent| NodeId(parent as u32)),
            subtree_end: ends[index],
            depth,
            local: *local,
            world,
            draws: start..draws.len() as u32,
            world_aabb: aabb,
        });
    }
    let bounds = nodes
        .iter()
        .fold(Aabb::empty(), |bounds, node| bounds.union(node.world_aabb));
    Document::new(Arc::new(Model {
        textures: Textures::default(),
        stats: ModelStats::default(),
        nodes,
        draws,
        primitives: prims,
        bounds,
        warnings: Vec::new(),
        source: Default::default(),
    }))
}

fn shift(x: f32) -> Affine3A {
    Affine3A::from_translation(Vec3::new(x, 0.5 * x, -x))
}

/// 0 根 ├1 腕 │├2 手 │└3 指 ├4 車輪 └5 胴 │└6 首  7 二本目の根
fn family() -> Document {
    build(&[
        (None, shift(1.0), vec![0]),
        (Some(0), shift(2.0), vec![1]),
        (Some(1), Affine3A::from_rotation_y(0.3), vec![0, 1]),
        (Some(1), Affine3A::from_scale(Vec3::splat(2.0)), vec![]),
        (Some(0), shift(-1.0), vec![1]),
        (Some(0), shift(0.25), vec![0]),
        (Some(5), shift(0.1), vec![1]),
        (None, shift(4.0), vec![0]),
    ])
}

fn random_doc(rng: &mut Rng, count: usize) -> Document {
    let mut specs: Vec<(Option<usize>, Affine3A, Vec<u32>)> = Vec::new();
    let mut path: Vec<usize> = Vec::new();
    for index in 0..count {
        let keep = if path.is_empty() {
            0
        } else {
            rng.below(path.len() + 1)
        };
        path.truncate(keep);
        let local = Affine3A::from_scale_rotation_translation(
            Vec3::splat(0.5 + rng.unit()),
            Quat::from_rotation_z(rng.unit() * 3.0),
            Vec3::new(rng.unit() * 4.0 - 2.0, rng.unit(), rng.unit() - 0.5),
        );
        let shapes = (0..rng.below(3)).map(|_| rng.below(2) as u32).collect();
        specs.push((path.last().copied(), local, shapes));
        path.push(index);
    }
    build(&specs)
}

/// 文書の中身をビット単位で比べるための文字列（部品の表・描画・鍵の表・全体の外形）。
fn snapshot(doc: &Document) -> String {
    let mut out = String::new();
    for (index, node) in doc.nodes().iter().enumerate() {
        let id = NodeId(index as u32);
        out.push_str(&format!(
            "{node:?} {:?} {:?} {:?}\n",
            doc.draws(id),
            doc.file_index(id),
            doc.id_of(node.key)
        ));
    }
    out.push_str(&format!("{:?}", doc.bounds()));
    out
}

/// 行きがけ順の約束（親が前にある、深さ、部分木の終わり、描画が続いている、鍵の表）を確かめる。
fn assert_tree(doc: &Document) {
    let nodes = doc.nodes();
    let mut cursor = 0;
    for (index, node) in nodes.iter().enumerate() {
        let index = index as u32;
        assert_eq!(doc.id_of(node.key), Some(NodeId(index)));
        assert_eq!(node.draws.start, cursor);
        cursor = node.draws.end;
        assert!(node.subtree_end > index && node.subtree_end as usize <= nodes.len());
        match node.parent {
            Some(parent) => {
                let up = &nodes[parent.0 as usize];
                assert!(parent.0 < index && index < up.subtree_end);
                assert!(node.subtree_end <= up.subtree_end);
                assert_eq!(node.depth, up.depth + 1);
            }
            None => assert_eq!(node.depth, 0),
        }
        if let Some(next) = nodes.get(index as usize + 1) {
            // 次の部品は、自分の子か、自分の部分木の外。
            let child = next.parent == Some(NodeId(index));
            assert_eq!(child, node.subtree_end > index + 1);
        }
    }
}

fn keys(values: &[u64]) -> Vec<NodeKey> {
    values.iter().copied().map(NodeKey).collect()
}

fn moved(doc: &Document, key: u64, after: Affine3A) -> Moved {
    let id = doc.id_of(NodeKey(key)).unwrap();
    let node = doc.node(id).unwrap();
    Moved {
        key: NodeKey(key),
        from_at: id.0,
        from_parent: node.parent.and_then(|parent| doc.key(parent)),
        before: node.local,
        after,
    }
}

fn names(doc: &Document) -> Vec<&str> {
    doc.nodes().iter().map(|node| &*node.name).collect()
}

#[test]
fn removing_many_matches_removing_one_by_one() {
    let mut batch = family();
    let mut single = family();
    let result = batch.remove_subtrees(&keys(&[7, 1, 6])).unwrap();
    for key in [1, 6, 7] {
        single.remove_subtree(NodeKey(key)).unwrap();
    }
    assert_eq!(snapshot(&batch), snapshot(&single));
    assert_tree(&batch);
    assert_eq!(names(&batch), ["部品0", "部品4", "部品5"]);
    // 返す並びは番号の昇順で、根の番号と親の鍵が入る。
    let cuts = result.value;
    assert_eq!(
        cuts.iter().map(|cut| cut.at).collect::<Vec<_>>(),
        vec![1, 6, 7]
    );
    assert_eq!(cuts[0].parent, Some(NodeKey(0)));
    assert_eq!(cuts[1].parent, Some(NodeKey(5)));
    assert_eq!(cuts[2].parent, None);
    assert_eq!(cuts[0].piece.nodes.len(), 3);
    assert_eq!(
        result.new_of_old,
        vec![0, u32::MAX, u32::MAX, u32::MAX, 1, 2, u32::MAX, u32::MAX]
    );
}

#[test]
fn inserting_the_cuts_back_restores_every_bit() {
    let mut doc = family();
    let before = snapshot(&doc);
    let cuts = doc.remove_subtrees(&keys(&[2, 4, 7])).unwrap().value;
    assert_ne!(snapshot(&doc), before);
    let result = doc.insert_subtrees(cuts).unwrap();
    assert_eq!(snapshot(&doc), before);
    assert_eq!(result.new_of_old, vec![0, 1, 3, 5, 6]);
    assert_tree(&doc);
}

#[test]
fn inserting_many_matches_inserting_one_by_one() {
    // 腕（1）と二本目の根（7）の写しを、それぞれ元の直後へ入れる。
    let mut batch = family();
    let (_, arm) = batch.duplicate_subtree(NodeKey(1)).unwrap();
    let (_, root) = batch.duplicate_subtree(NodeKey(7)).unwrap();
    let mut single = batch.clone();
    let cuts = vec![
        Cut {
            at: 4,
            parent: Some(NodeKey(0)),
            piece: arm.clone(),
        },
        Cut {
            at: 11,
            parent: None,
            piece: root.clone(),
        },
    ];
    let result = batch.insert_subtrees(cuts).unwrap();
    let after = |key: u64| Place {
        parent: Some(NodeKey(0)),
        next_sibling: Some(NodeKey(key)),
    };
    single.insert_subtree(after(4), arm).unwrap();
    single
        .insert_subtree(
            Place {
                parent: None,
                next_sibling: None,
            },
            root,
        )
        .unwrap();
    assert_eq!(snapshot(&batch), snapshot(&single));
    assert_tree(&batch);
    assert_eq!(result.new_of_old, vec![0, 1, 2, 3, 7, 8, 9, 10]);
}

#[test]
fn refused_changes_leave_the_document_untouched() {
    let mut doc = family();
    let before = snapshot(&doc);
    // 根が別の根の中にある・同じ鍵が2回ある・鍵が無い・空。
    for bad in [keys(&[1, 2]), keys(&[4, 4]), keys(&[4, 99]), keys(&[])] {
        assert!(doc.remove_subtrees(&bad).is_err());
        assert_eq!(snapshot(&doc), before);
    }
    // 入れる場所が、親と合わない・並びの外・部分木の途中。
    let (_, piece) = doc.duplicate_subtree(NodeKey(4)).unwrap();
    for (at, parent) in [
        (4, Some(NodeKey(5))),
        (40, None),
        (2, None),
        (8, Some(NodeKey(99))),
    ] {
        let cut = Cut {
            at,
            parent,
            piece: piece.clone(),
        };
        let (error, back) = doc.insert_subtrees(vec![cut]).unwrap_err();
        assert_eq!(error, DocError::InvalidPlace);
        assert_eq!(back[0].piece, piece);
        assert_eq!(snapshot(&doc), before);
    }
    // 文書にある鍵を持つ部分木は入れられない。
    let own = doc.clone().remove_subtrees(&keys(&[4])).unwrap().value;
    assert_eq!(
        doc.insert_subtrees(own).unwrap_err().0,
        DocError::InvalidPiece
    );
    // 付け替え: 行き先が自分・自分の子孫・無い鍵、次の兄弟も一緒に動く、有限でない行列。
    let into = |key: u64| Place {
        parent: Some(NodeKey(key)),
        next_sibling: None,
    };
    let arm = moved(&doc, 1, shift(0.0));
    for place in [into(1), into(3), into(99)] {
        assert_eq!(
            doc.move_subtrees(place, &[arm], true),
            Err(DocError::InvalidPlace)
        );
    }
    let before_wheel = Place {
        parent: Some(NodeKey(0)),
        next_sibling: Some(NodeKey(4)),
    };
    let wheel = moved(&doc, 4, shift(0.0));
    assert_eq!(
        doc.move_subtrees(before_wheel, &[arm, wheel], true),
        Err(DocError::InvalidPlace)
    );
    let mut broken = arm;
    broken.after.translation.x = f32::NAN;
    assert_eq!(
        doc.move_subtrees(into(5), &[broken], true),
        Err(DocError::NonFinite)
    );
    // 移す前の番号や親が今の文書と合わない・並びが昇順でない。
    let mut stale = arm;
    stale.from_at = 2;
    assert_eq!(
        doc.move_subtrees(into(5), &[stale], true),
        Err(DocError::InvalidPiece)
    );
    assert_eq!(
        doc.move_subtrees(into(5), &[wheel, arm], true),
        Err(DocError::InvalidPiece)
    );
    assert_eq!(snapshot(&doc), before);
}

#[test]
fn moving_keeps_the_order_and_every_world_matrix() {
    let mut doc = family();
    let before = snapshot(&doc);
    let worlds: Vec<(NodeKey, Affine3A)> = doc.nodes().iter().map(|n| (n.key, n.world)).collect();
    // 手（2）と車輪（4）を、胴（5）の子の末尾へ。
    let list = [moved(&doc, 2, shift(9.0)), moved(&doc, 4, shift(8.0))];
    let to = Place {
        parent: Some(NodeKey(5)),
        next_sibling: None,
    };
    let result = doc.move_subtrees(to, &list, true).unwrap();
    assert_tree(&doc);
    assert_eq!(
        names(&doc),
        [
            "部品0", "部品1", "部品3", "部品5", "部品6", "部品2", "部品4", "部品7"
        ]
    );
    assert_eq!(result.new_of_old, vec![0, 1, 5, 2, 6, 3, 4, 7]);
    for key in [2, 4] {
        let id = doc.id_of(NodeKey(key)).unwrap();
        assert_eq!(doc.node(id).unwrap().parent, doc.id_of(NodeKey(5)));
        assert_eq!(doc.node(id).unwrap().depth, 2);
    }
    assert_eq!(
        doc.node(doc.id_of(NodeKey(2)).unwrap()).unwrap().local,
        shift(9.0)
    );
    // `world` は1ビットも変わらない（見た目を保つ操作）。
    for (key, world) in &worlds {
        let now = doc.node(doc.id_of(*key).unwrap()).unwrap().world;
        assert_eq!(format!("{now:?}"), format!("{world:?}"));
    }
    // 逆向きで、元とビット単位で同じ文書に戻る。
    let back = doc.move_subtrees(to, &list, false).unwrap();
    assert_eq!(snapshot(&doc), before);
    assert_eq!(back.new_of_old, vec![0, 1, 3, 5, 6, 2, 4, 7]);
}

#[test]
fn moving_to_the_top_level_and_before_a_sibling() {
    let mut doc = family();
    let before = snapshot(&doc);
    // 首（6）を最上位の末尾へ。
    let neck = [moved(&doc, 6, shift(0.5))];
    let top = Place {
        parent: None,
        next_sibling: None,
    };
    doc.move_subtrees(top, &neck, true).unwrap();
    assert_tree(&doc);
    assert_eq!(names(&doc).last(), Some(&"部品6"));
    assert_eq!(doc.nodes().last().unwrap().depth, 0);
    doc.move_subtrees(top, &neck, false).unwrap();
    assert_eq!(snapshot(&doc), before);
    // 胴（5。子に首）を、腕（1）の直前へ。同じ親の中での移動。
    let body = [moved(&doc, 5, shift(0.25))];
    let before_arm = Place {
        parent: Some(NodeKey(0)),
        next_sibling: Some(NodeKey(1)),
    };
    doc.move_subtrees(before_arm, &body, true).unwrap();
    assert_tree(&doc);
    assert_eq!(
        names(&doc),
        [
            "部品0", "部品5", "部品6", "部品1", "部品2", "部品3", "部品4", "部品7"
        ]
    );
    doc.move_subtrees(before_arm, &body, false).unwrap();
    assert_eq!(snapshot(&doc), before);
}

#[test]
fn names_and_empty_pieces() {
    let mut doc = family();
    let old = doc.set_name(NodeKey(4), Arc::from("前輪")).unwrap();
    assert_eq!(&*old, "部品4");
    assert_eq!(doc.name(NodeId(4)), "前輪");
    assert_eq!(
        doc.set_name(NodeKey(99), Arc::from("x")),
        Err(DocError::UnknownKey(NodeKey(99)))
    );
    // まとめ役は、形状を持たず、親と同じ `world` になる。
    let place = Place {
        parent: Some(NodeKey(1)),
        next_sibling: Some(NodeKey(2)),
    };
    let (at, piece) = doc.empty_piece("まとめ", place).unwrap();
    assert_eq!(at, place);
    let node = &piece.nodes[0];
    assert!(piece.draws.is_empty() && node.draws.is_empty());
    assert!(node.world_aabb.is_empty());
    assert_eq!(node.local, Affine3A::IDENTITY);
    assert_eq!(node.world, doc.node(NodeId(1)).unwrap().world);
    let key = node.key;
    doc.insert_subtree(at, piece).unwrap();
    assert_eq!(doc.id_of(key), Some(NodeId(2)));
    assert_tree(&doc);
    let missing = Place {
        parent: Some(NodeKey(99)),
        next_sibling: None,
    };
    assert_eq!(
        doc.empty_piece("x", missing).unwrap_err(),
        DocError::InvalidPlace
    );
}

/// 重ならない部分木の根を、乱数でいくつか選ぶ（鍵）。
fn pick_roots(rng: &mut Rng, doc: &Document) -> Vec<NodeKey> {
    let count = doc.node_count() as u32;
    let mut roots = Vec::new();
    let mut index = 0;
    while index < count {
        if rng.below(4) == 0 {
            roots.push(doc.key(NodeId(index)).unwrap());
            index = doc.subtree_end(NodeId(index));
        } else {
            index += 1;
        }
    }
    if roots.is_empty() {
        roots.push(doc.key(NodeId(rng.below(count as usize) as u32)).unwrap());
    }
    roots
}

#[test]
fn two_hundred_random_documents_round_trip() {
    let mut rng = Rng(0x5EED_2026_1201_0001);
    for round in 0..200 {
        let count = 2 + rng.below(40);
        let mut doc = random_doc(&mut rng, count);
        let before = snapshot(&doc);
        let roots = pick_roots(&mut rng, &doc);

        // 削除: 1個ずつの結果と同じ。戻すと元と同じ。
        let mut single = doc.clone();
        for key in &roots {
            single.remove_subtree(*key).unwrap();
        }
        let cuts = doc.remove_subtrees(&roots).unwrap().value;
        assert_eq!(snapshot(&doc), snapshot(&single), "round {round}");
        assert_tree(&doc);
        doc.insert_subtrees(cuts).unwrap();
        assert_eq!(snapshot(&doc), before, "round {round}");

        // 付け替え: 動かす部分木の外の部品（または最上位）の子へ。次の兄弟は、あれば乱数で選ぶ。
        let inside = |doc: &Document, id: u32| {
            roots.iter().any(|key| {
                let root = doc.id_of(*key).unwrap();
                doc.subtree(root).contains(&id)
            })
        };
        let outside: Vec<u32> = (0..count as u32).filter(|id| !inside(&doc, *id)).collect();
        let parent = if outside.is_empty() || rng.below(4) == 0 {
            None
        } else {
            Some(NodeId(outside[rng.below(outside.len())]))
        };
        let siblings: Vec<u32> = outside
            .iter()
            .copied()
            .filter(|id| doc.parent(NodeId(*id)) == parent)
            .collect();
        let next = if siblings.is_empty() || rng.below(2) == 0 {
            None
        } else {
            Some(siblings[rng.below(siblings.len())])
        };
        let to = Place {
            parent: parent.and_then(|id| doc.key(id)),
            next_sibling: next.and_then(|id| doc.key(NodeId(id))),
        };
        let list: Vec<Moved> = roots
            .iter()
            .map(|key| moved(&doc, key.0, shift(rng.unit())))
            .collect();
        let mut sorted = list.clone();
        sorted.sort_by_key(|m| m.from_at);
        doc.move_subtrees(to, &sorted, true).unwrap();
        assert_tree(&doc);
        assert_eq!(doc.node_count(), count, "round {round}");
        // 動かした根は、順を保って行き先に続けて並ぶ。
        let placed: Vec<u32> = sorted.iter().map(|m| doc.id_of(m.key).unwrap().0).collect();
        for (pair, m) in placed.windows(2).zip(&sorted) {
            let end = doc.subtree_end(NodeId(pair[0]));
            assert_eq!(end, pair[1], "round {round} {:?}", m.key);
        }
        for id in &placed {
            assert_eq!(doc.parent(NodeId(*id)).and_then(|p| doc.key(p)), to.parent);
        }
        if let Some(next) = to.next_sibling {
            let last = *placed.last().unwrap();
            assert_eq!(doc.id_of(next).unwrap().0, doc.subtree_end(NodeId(last)));
        }
        doc.move_subtrees(to, &sorted, false).unwrap();
        assert_eq!(snapshot(&doc), before, "round {round}");
    }
}
