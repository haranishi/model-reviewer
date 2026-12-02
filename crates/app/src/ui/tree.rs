//! 右の部品一覧。見えている行だけを描く。開閉とスクロール位置は egui の一時メモリに置く。
//! 部品は文書（`Session::doc`）から読む。開閉の記憶は `NodeKey` で持つので、部品の追加や削除で
//! 並びがずれても、同じ部品の開閉が保たれる。

use std::collections::HashSet;
use std::ops::Range;

use model_reviewer_core::doc::{DocNode, NodeKey};
use model_reviewer_core::scene::NodeId;

use crate::command::Command;
use crate::session::Session;
use crate::theme;

use super::ids;
use super::reg;

const ROW_H: f32 = 22.0;
const BAND: f32 = 4.0;
const EYE_W: f32 = 18.0;
const TRI_W: f32 = 16.0;
const INDENT: f32 = 14.0;
/// 字下げを打ち切ってでも、名前に残す幅。
const NAME_MIN: f32 = 96.0;

/// 行の字下げ。深さに比例するが、開閉の印と名前の幅（`NAME_MIN`）が残る所で打ち切る
/// （深い枝でも、行を選ぶ・運ぶ・名前を直すができる）。打ち切った先の行は、同じ字下げに並ぶ。
fn row_indent(depth: u32, row_width: f32) -> f32 {
    let room = (row_width - BAND - EYE_W - TRI_W - NAME_MIN).max(0.0);
    (depth as f32 * INDENT).min(room)
}

#[derive(Clone, Debug, Default)]
struct TreeMem {
    model_ptr: usize,
    collapsed: HashSet<NodeKey>,
    selection_ready: bool,
    seen_selection: Option<NodeId>,
    scroll: f32,
    viewport_h: f32,
    /// 名前を打ち直している行。
    renaming: Option<Renaming>,
    /// ドラッグで運んでいる行。
    dragging: Option<Carried>,
}

/// 運んでいるもの。掴んだときに決め、離すまで変えない。
#[derive(Clone, Debug, PartialEq)]
struct Carried {
    /// 掴んだ行。
    grabbed: NodeKey,
    /// 運ぶ根。掴んだ行が選択に入っていれば選択の根の全部、入っていなければその行だけ。
    roots: Vec<NodeKey>,
}

impl Carried {
    /// `node` の行を掴んだときに運ぶもの。
    fn grab(session: &Session, node: NodeId) -> Option<Self> {
        let doc = session.doc.as_ref()?;
        let grabbed = doc.key(node)?;
        let roots = if session.is_picked(node) {
            session
                .selection_roots()
                .iter()
                .filter_map(|root| doc.key(*root))
                .collect()
        } else {
            vec![grabbed]
        };
        Some(Self { grabbed, roots })
    }
}

/// 行のドラッグの、このフレームの様子。落とせるのは、運ぶ部分木の外の行と、見出し
/// （一番上の階層）。
struct RowDrag {
    node: NodeId,
    /// 運ぶ部分木の範囲。この中の行へは落とせない（自分と子孫）。
    ranges: Vec<Range<u32>>,
    pointer: Option<egui::Pos2>,
    /// ポインタが行の上にあるか（落とせない行も含む）。
    over_row: bool,
    /// 落とす先。`Some(None)` は一番上の階層。
    target: Option<Option<NodeId>>,
    /// ポインタの下の、落とせない行（運ぶ部分木の中。掴んだ行そのものは除く）。ここで離したら
    /// 理由を出す。
    inside: Option<NodeId>,
}

impl RowDrag {
    /// 運ぶものが、掴んだときのままなら続ける。部品が消えた・選択が変わった・編集できなく
    /// なったときは `None`（運ぶのをやめる。掴んだときと違う部品を動かさない）。
    fn of(session: &Session, carried: &Carried, pointer: Option<egui::Pos2>) -> Option<Self> {
        let doc = session.doc.as_ref()?;
        let node = doc.id_of(carried.grabbed)?;
        if session.edits_locked() || Carried::grab(session, node).as_ref() != Some(carried) {
            return None;
        }
        let ranges = carried
            .roots
            .iter()
            .filter_map(|key| doc.id_of(*key))
            .map(|root| doc.subtree(root))
            .collect();
        Some(Self {
            node,
            ranges,
            pointer,
            over_row: false,
            target: None,
            inside: None,
        })
    }

    fn carries(&self, id: NodeId) -> bool {
        self.ranges.iter().any(|range| range.contains(&id.0))
    }
}

/// 落とせる場所の枠。
fn paint_drop_frame(painter: &egui::Painter, rect: egui::Rect) {
    painter.rect_stroke(
        rect.shrink(1.0),
        3.0,
        egui::Stroke::new(1.5, theme::SELECTION),
        egui::StrokeKind::Inside,
    );
}

/// 名前の入力の途中。行の上に1行の入力欄を重ねる。Enter で確定し、Esc と欄の外のクリックで戻す。
#[derive(Clone, Debug)]
struct Renaming {
    key: NodeKey,
    text: String,
    /// 入力欄に入力位置を渡したか（始めた回に1度だけ渡す）。
    focused: bool,
}

pub fn show(ui: &mut egui::Ui, session: &Session, out: &mut Vec<Command>) -> usize {
    let header = ui.label("部品");
    // 見出しの行の全幅が、行のドラッグで「一番上の階層へ出す」ときの落とし先になる。
    let top_rect = egui::Rect::from_min_max(
        header.rect.min,
        egui::pos2(
            ui.max_rect().max.x.max(header.rect.max.x),
            header.rect.max.y,
        ),
    );
    reg(ids::PARTS_TOP, &header.with_new_rect(top_rect));
    let response = ui.add_enabled(!session.edits_locked(), egui::Button::new("すべて表示"));
    reg(ids::PARTS_SHOW_ALL, &response);
    if response.clicked() {
        out.push(Command::ShowAll);
    }
    let Some(model_ptr) = session
        .doc
        .as_ref()
        .map(|doc| std::sync::Arc::as_ptr(doc.base()) as usize)
    else {
        return 0;
    };
    let mem_id = egui::Id::unique("parts.tree");
    let mut mem = ui
        .data(|data| data.get_temp::<TreeMem>(mem_id))
        .unwrap_or_default();
    if mem.model_ptr != model_ptr {
        mem = TreeMem {
            model_ptr,
            selection_ready: false,
            ..TreeMem::default()
        };
    }
    // 行のドラッグ。押している間だけ続き、離した回に落とす。
    let (pointer, down, released) = ui.input(|input| {
        (
            input.pointer.interact_pos(),
            input.pointer.primary_down(),
            input.pointer.primary_released(),
        )
    });
    let mut drag = mem
        .dragging
        .as_ref()
        .filter(|_| down || released)
        .and_then(|carried| RowDrag::of(session, carried, pointer));
    // Esc は運ぶのをやめる。この Esc に、選択の解除など、ほかの働きをさせない。
    if drag.is_some() && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        crate::app::mark_text_escape(ui.ctx());
        drag = None;
    }
    if drag.is_none() {
        mem.dragging = None;
    }
    let selection = session.selection;
    let (scroll_row, total) = {
        let nodes = session.doc.as_ref().map(|doc| doc.nodes()).unwrap_or(&[]);
        let mut scroll_row = sync_selection(ui, selection, nodes, &mut mem);
        // F2: 基準の部品の行で、名前の入力を始める。畳まれていれば開き、見える所へ送る。
        let request = egui::Id::unique(ids::PARTS_RENAME_REQUEST);
        if ui.data_mut(|data| data.remove_temp::<bool>(request)) == Some(true)
            && !session.edits_locked()
            && let Some(id) = selection
            && let Some(node) = nodes.get(id.0 as usize)
        {
            mem.renaming = Some(Renaming {
                key: node.key,
                text: node.name.to_string(),
                focused: false,
            });
            reveal(nodes, &mut mem.collapsed, id);
            scroll_row = row_of(nodes, &mem.collapsed, id.0 as usize);
        }
        // 打ち直している部品が消えたら（取り消しなど）、入力をやめる。
        if mem
            .renaming
            .as_ref()
            .is_some_and(|renaming| !nodes.iter().any(|node| node.key == renaming.key))
        {
            mem.renaming = None;
        }
        let total = visible_len(nodes, &mem.collapsed);
        (scroll_row, total)
    };
    let stride = ROW_H + ui.spacing().item_spacing.y;
    let content_h = (stride * total as f32 - ui.spacing().item_spacing.y).max(0.0);
    // 一覧の高さは、このフレームの残りの高さで決まる（`auto_shrink` なし）。前のフレームの値を
    // 使うと、選ぶと同時に下の「寸法」が出て一覧が縮んだとき、選んだ行が隠れたままになる。
    let viewport_h = if ui.available_height() > 1.0 {
        ui.available_height()
    } else {
        mem.viewport_h
    };
    let mut area = egui::ScrollArea::vertical()
        .id_salt("parts.rows")
        .animated(false)
        .auto_shrink([false, false]);
    // 一覧が伸びて行が収まるようになったら（選択を外して下の欄が消えた、など）、送りをその回の
    // うちに詰める。egui に任せると1回遅れ、その1回だけ行が古い位置に描かれる（押した行が
    // 次の回には別の行になる）。
    let max_scroll = (content_h - viewport_h).max(0.0);
    if mem.scroll > max_scroll {
        area = area.vertical_scroll_offset(max_scroll);
    }
    if let Some(row) = scroll_row
        && let Some(offset) = reveal_offset(mem.scroll, viewport_h, content_h, row, stride, ROW_H)
    {
        area = area.vertical_scroll_offset(offset);
    }
    let mut painted = 0;
    let output = area.show_rows(ui, ROW_H, total, |ui, range| {
        painted = paint_range(ui, session, &mut mem, &mut drag, range, out);
    });
    mem.scroll = output.state.clamped_offset().y;
    mem.viewport_h = output.inner_rect.height();
    if let Some(mut drag) = drag {
        finish_drag(ui, &mut drag, top_rect, output.inner_rect);
        if released {
            // 自分の中の行で離したときも送る。断る理由は、付け替えの確かめが出す（要件4.3）。
            if let Some(into) = drag.target.or(drag.inside.map(Some)) {
                out.push(Command::MoveInto {
                    node: drag.node,
                    into,
                });
            }
            mem.dragging = None;
        }
    }
    ui.data_mut(|data| data.insert_temp(mem_id, mem));
    painted
}

/// 行のドラッグの仕上げ。見出しと、一覧の空いた所は「一番上の階層」になる。落とせる場所の枠と、
/// ポインタの形で、落とせるかどうかを知らせる。
fn finish_drag(ui: &egui::Ui, drag: &mut RowDrag, top_rect: egui::Rect, list_rect: egui::Rect) {
    let over_top = drag
        .pointer
        .is_some_and(|pos| top_rect.contains(pos) || (list_rect.contains(pos) && !drag.over_row));
    if over_top {
        drag.target = Some(None);
    }
    let painter = ui.painter();
    // 運んでいる間は、見出しの右に、落とすとどうなるかを出す。
    painter.text(
        egui::pos2(top_rect.min.x + 44.0, top_rect.center().y),
        egui::Align2::LEFT_CENTER,
        "ここへ落とすと一番上へ",
        egui::FontId::proportional(theme::BODY_SIZE - 1.0),
        theme::TEXT_WEAK,
    );
    if over_top {
        paint_drop_frame(painter, top_rect.expand2(egui::vec2(2.0, 1.0)));
    }
    ui.ctx().set_cursor_icon(if drag.target.is_some() {
        egui::CursorIcon::Grabbing
    } else {
        egui::CursorIcon::NoDrop
    });
}

/// 選択行がすでに見えていれば動かさない。見えないときだけ、内容の高さ以内で収まる位置へ送る。
fn reveal_offset(
    scroll: f32,
    viewport_h: f32,
    content_h: f32,
    row: usize,
    stride: f32,
    row_h: f32,
) -> Option<f32> {
    if viewport_h <= 1.0 || stride <= 0.0 {
        return None;
    }
    let max_scroll = (content_h - viewport_h).max(0.0);
    let row_top = row as f32 * stride;
    let row_bottom = row_top + row_h;
    let visible_bottom = scroll + viewport_h;
    let eps = 1.0;
    if row_top >= scroll - eps && row_bottom <= visible_bottom + eps {
        return None;
    }
    let target = if row_top < scroll {
        row_top
    } else {
        row_bottom - viewport_h
    };
    let target = target.clamp(0.0, max_scroll);
    if (target - scroll).abs() < 0.5 {
        None
    } else {
        Some(target)
    }
}

fn sync_selection(
    ui: &egui::Ui,
    selection: Option<NodeId>,
    nodes: &[DocNode],
    mem: &mut TreeMem,
) -> Option<usize> {
    let skip_id = egui::Id::unique("parts.tree.skip");
    let skip = ui.data(|data| data.get_temp::<NodeId>(skip_id));
    ui.data_mut(|data| {
        data.remove::<NodeId>(skip_id);
    });
    // ツリー自身のクリックは、コマンド適用がこのフレームの後なので次のフレームで届く。
    let from_tree = selection.is_some() && skip == selection;
    if !mem.selection_ready {
        mem.selection_ready = true;
        mem.seen_selection = selection;
        return None;
    }
    if selection == mem.seen_selection {
        return None;
    }
    mem.seen_selection = selection;
    if from_tree {
        return None;
    }
    let id = selection?;
    let index = id.0 as usize;
    nodes.get(index)?;
    reveal(nodes, &mut mem.collapsed, id);
    row_of(nodes, &mem.collapsed, index)
}

fn paint_range(
    ui: &mut egui::Ui,
    session: &Session,
    mem: &mut TreeMem,
    drag: &mut Option<RowDrag>,
    range: Range<usize>,
    out: &mut Vec<Command>,
) -> usize {
    let indices = {
        let nodes = session.doc.as_ref().map(|doc| doc.nodes()).unwrap_or(&[]);
        indices_for(nodes, &mem.collapsed, range)
    };
    let count = indices.len();
    for index in indices {
        paint_row(ui, session, mem, drag, index, out);
    }
    count
}

fn paint_row(
    ui: &mut egui::Ui,
    session: &Session,
    mem: &mut TreeMem,
    drag: &mut Option<RowDrag>,
    index: usize,
    out: &mut Vec<Command>,
) {
    let Some((name, depth, subtree_end, key)) = session.doc.as_ref().and_then(|doc| {
        doc.nodes()
            .get(index)
            .map(|node| (node.name.clone(), node.depth, node.subtree_end, node.key))
    }) else {
        return;
    };
    let id = NodeId(index as u32);
    let (own, effective) = visibility(session, id);
    // 強調は、選択の集合に入っている行の全部。基準の部品は印で見分ける（下の `paint_mark`）。
    let selected = session.is_picked(id);
    let primary = session.selection == Some(id);
    let several = session.picked_count() > 1;
    let width = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, ROW_H), egui::Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    if selected {
        painter.rect_filled(
            egui::Rect::from_min_max(rect.min, egui::pos2(rect.min.x + BAND, rect.max.y)),
            0.0,
            theme::SELECTION,
        );
    }
    // 目の印は字下げしない。左端（帯の分だけ）に固定する。
    let eye_rect = egui::Rect::from_min_size(
        egui::pos2(rect.min.x + BAND, rect.min.y),
        egui::vec2(EYE_W, ROW_H),
    );
    let tri_x = eye_rect.max.x + row_indent(depth, rect.width());
    let tri_rect =
        egui::Rect::from_min_size(egui::pos2(tri_x, rect.min.y), egui::vec2(TRI_W, ROW_H));
    let has_children = subtree_end as usize > index + 1;
    let locked = session.edits_locked();
    let eye = ui.interact(
        eye_rect,
        egui::Id::unique((ids::PARTS_EYE, id.0)),
        if locked {
            egui::Sense::hover()
        } else {
            egui::Sense::click()
        },
    );
    let expand = has_children.then(|| {
        ui.interact(
            tri_rect,
            egui::Id::unique((ids::PARTS_EXPAND, id.0)),
            egui::Sense::click(),
        )
    });
    let name_x = tri_rect.max.x;
    let name_rect = egui::Rect::from_min_max(egui::pos2(name_x, rect.min.y), rect.max);
    if mem.renaming.as_ref().is_some_and(|r| r.key == key) {
        paint_eye(&painter, eye_rect.center(), own, effective, locked);
        rename_field(ui, mem, id, name_rect, out);
        return;
    }
    // 行は、押して動かさずに離すとクリック（選択）、動かすとドラッグ（親の付け替え）になる。
    let row = ui.interact(
        name_rect,
        egui::Id::unique((ids::PARTS_ROW, id.0)),
        if locked {
            egui::Sense::click()
        } else {
            egui::Sense::click_and_drag()
        },
    );
    if !locked && row.drag_started_by(egui::PointerButton::Primary) {
        mem.dragging = Carried::grab(session, id);
    }
    // 運んでいる間、ポインタの下の行が落とし先になる。自分と子孫には枠を出さない。
    // 行と行のすき間は、近い方の行に入れる（すき間で離して、一番上の階層へ出さない）。
    let reach = rect.expand2(egui::vec2(0.0, ui.spacing().item_spacing.y * 0.5));
    if let Some(drag) = drag.as_mut()
        && drag.pointer.is_some_and(|pos| {
            reach.contains(pos) && ui.clip_rect().contains(pos) && !drag.over_row
        })
    {
        drag.over_row = true;
        if !drag.carries(id) {
            drag.target = Some(Some(id));
            paint_drop_frame(&painter, rect);
        } else if id != drag.node {
            drag.inside = Some(id);
        }
    }

    let eye_label = if !own {
        format!("非表示 {name}")
    } else if !effective {
        format!("親により非表示 {name}")
    } else {
        format!("表示 {name}")
    };
    eye.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !locked, &eye_label));
    let eye_name = format!("{}.{}", ids::PARTS_EYE, id.0);
    reg(&eye_name, &eye);
    if let Some(expand) = &expand {
        let label = format!("開閉 {name}");
        expand.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &label));
        let expand_name = format!("{}.{}", ids::PARTS_EXPAND, id.0);
        reg(&expand_name, expand);
    }
    row.widget_info(|| {
        // 読み上げにも、基準かどうかを言葉で渡す（色と印だけに頼らない）。
        let label = match (several && selected, primary) {
            (true, true) => format!("{name}（基準）"),
            _ => name.to_string(),
        };
        egui::WidgetInfo::selected(egui::Role::ListItem, true, selected, label)
    });
    let row_name = format!("{}.{}", ids::PARTS_ROW, id.0);
    reg(&row_name, &row);

    paint_eye(&painter, eye_rect.center(), own, effective, locked);
    if has_children {
        let collapsed = mem.collapsed.contains(&key);
        let icon = egui::Rect::from_center_size(tri_rect.center(), egui::vec2(9.0, 7.0));
        // 0 が下向き（開いている）。畳むと右向き。
        let rotation = if collapsed {
            -std::f32::consts::FRAC_PI_2
        } else {
            0.0
        };
        painter.add(egui::Shape::rotated_triangle(icon, rotation, theme::TEXT));
    }
    let name_color = if own && !effective {
        theme::TEXT_WEAK
    } else {
        theme::TEXT
    };
    let galley = painter.layout_no_wrap(
        name.to_string(),
        egui::FontId::proportional(theme::BODY_SIZE),
        name_color,
    );
    let text_pos = egui::pos2(name_x, rect.center().y - galley.size().y * 0.5);
    painter.galley(text_pos, galley.clone(), name_color);
    // `RichText::strong` は色が濃くなるだけなので、選択は帯に加えてもう一度ずらして太くする。
    if selected {
        painter.galley(text_pos + egui::vec2(0.7, 0.0), galley, name_color);
    }
    // 複数を選んでいる間は、行の右端に印を付ける。基準は「●」、ほかの選択は「○」。
    // 選択が1個のときは、今までどおり帯と太字だけ。
    if several && selected {
        paint_mark(
            &painter,
            egui::pos2(rect.max.x - MARK_INSET, rect.center().y),
            primary,
        );
    }

    if !locked && eye.clicked() {
        out.push(Command::SetVisible {
            node: id,
            visible: !own,
        });
    } else if expand.as_ref().is_some_and(egui::Response::clicked) {
        if !mem.collapsed.remove(&key) {
            mem.collapsed.insert(key);
        }
    } else if row.double_clicked() && !locked {
        // ダブルクリックで名前を打ち直す（1回目のクリックで、その行が選ばれている）。
        mem.renaming = Some(Renaming {
            key,
            text: name.to_string(),
            focused: false,
        });
    } else if row.clicked() {
        // Cmd（Windows と Linux は Ctrl）は1行を足すか外す。Shift は基準の行から押した行までの
        // 見えている行を選ぶ。どちらも無ければ、その行だけを選ぶ。
        let modifiers = super::click_modifiers(ui);
        let command = if modifiers.command {
            Command::SelectToggle(id)
        } else if modifiers.shift
            && let Some(anchor) = session.selection
        {
            let nodes = session.doc.as_ref().map(|doc| doc.nodes()).unwrap_or(&[]);
            Command::SelectRows {
                ids: rows_between(nodes, &mem.collapsed, anchor.0 as usize, index),
                primary: id,
            }
        } else {
            Command::Select(Some(id))
        };
        out.push(command);
        ui.data_mut(|data| data.insert_temp(egui::Id::unique("parts.tree.skip"), id));
    }
}

/// 名前の入力欄。Enter で確定（`Command::Rename`）、Esc と欄の外のクリックで戻す。入力位置が
/// ある間は、キーの操作は入力欄のものになる（ほかのキーの操作は働かない）。
fn rename_field(
    ui: &mut egui::Ui,
    mem: &mut TreeMem,
    id: NodeId,
    rect: egui::Rect,
    out: &mut Vec<Command>,
) {
    let Some(renaming) = mem.renaming.as_mut() else {
        return;
    };
    let field = egui::Id::unique(ids::PARTS_RENAME);
    let edit = ui.put(
        rect,
        egui::TextEdit::singleline(&mut renaming.text)
            .id(field)
            .desired_width(rect.width())
            .margin(egui::Margin::symmetric(2, 0)),
    );
    reg(ids::PARTS_RENAME, &edit);
    if !renaming.focused {
        // 始めた回に入力位置を渡し、今の名前を全部選ぶ（打った字が前の名前を置き換える）。
        renaming.focused = true;
        edit.request_focus();
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), field).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::default(),
                egui::text::CCursor::end_of_str(&renaming.text),
            )));
        state.store(ui.ctx(), field);
        return;
    }
    // `Response::has_focus` は前面でないウィンドウで常に偽になるので、egui の記憶で確かめる。
    // 入力位置が無くなっていれば（Enter・Esc・欄の外のクリック・行が画面の外へ出た）終える。
    if ui.memory(|memory| memory.has_focus(field)) {
        return;
    }
    if edit.lost_focus() {
        let (enter, escape) = ui.input(|input| {
            (
                input.key_pressed(egui::Key::Enter),
                input.key_pressed(egui::Key::Escape),
            )
        });
        if enter {
            out.push(Command::Rename {
                node: id,
                name: renaming.text.clone(),
            });
        } else if escape {
            // この Esc は入力をやめるためのもの。選択の解除など、ほかの Esc の働きをさせない。
            crate::app::mark_text_escape(ui.ctx());
        }
    }
    mem.renaming = None;
}

/// 行の右端からの、選択の印の中心の位置。
const MARK_INSET: f32 = 9.0;

/// 選択の印。基準は塗りつぶした丸、ほかの選択は輪。
fn paint_mark(painter: &egui::Painter, center: egui::Pos2, primary: bool) {
    if primary {
        painter.circle_filled(center, 3.5, theme::SELECTION);
    } else {
        painter.circle_stroke(center, 3.0, egui::Stroke::new(1.3, theme::SELECTION));
    }
}

/// 2つの部品の間（両端を含む）の、見えている行の番号。畳んだ行の子孫は数えない。
fn rows_between(
    nodes: &[DocNode],
    collapsed: &HashSet<NodeKey>,
    a: usize,
    b: usize,
) -> Vec<NodeId> {
    let (low, high) = (a.min(b), a.max(b));
    let mut found = Vec::new();
    let mut index = 0;
    while index < nodes.len() && index <= high {
        if index >= low {
            found.push(NodeId(index as u32));
        }
        index = advance(nodes, collapsed, index);
    }
    found
}

/// 目の形の印。表示中は開いた目、自分で隠すと濃い斜線、親に隠されると薄い目に薄い斜線。
/// 読み込み中で押せない間は、全体を薄くする。
fn paint_eye(
    painter: &egui::Painter,
    center: egui::Pos2,
    own: bool,
    effective: bool,
    locked: bool,
) {
    let faint = theme::TEXT.gamma_multiply(0.45);
    let color = if locked || (own && !effective) {
        faint
    } else {
        theme::TEXT
    };
    let radius = egui::vec2(6.5, 4.0);
    painter.add(egui::Shape::ellipse_stroke(
        center,
        radius,
        egui::Stroke::new(1.3, color),
    ));
    painter.circle_filled(center, 1.8, color);
    if !own || !effective {
        let delta = egui::vec2(6.0, 6.0);
        let width = if own { 1.5 } else { 2.0 };
        painter.line_segment(
            [center - delta, center + delta],
            egui::Stroke::new(width, color),
        );
    }
}

fn visibility(session: &Session, id: NodeId) -> (bool, bool) {
    match &session.review {
        Some(review) => (review.visibility.own(id), review.visibility.effective(id)),
        None => (true, true),
    }
}

fn reveal(nodes: &[DocNode], collapsed: &mut HashSet<NodeKey>, id: NodeId) {
    let mut parent = nodes.get(id.0 as usize).and_then(|node| node.parent);
    while let Some(current) = parent {
        let Some(node) = nodes.get(current.0 as usize) else {
            break;
        };
        collapsed.remove(&node.key);
        parent = node.parent;
    }
}

fn visible_len(nodes: &[DocNode], collapsed: &HashSet<NodeKey>) -> usize {
    if collapsed.is_empty() {
        return nodes.len();
    }
    let mut count = 0;
    let mut index = 0;
    while index < nodes.len() {
        count += 1;
        index = advance(nodes, collapsed, index);
    }
    count
}

fn row_of(nodes: &[DocNode], collapsed: &HashSet<NodeKey>, target: usize) -> Option<usize> {
    if collapsed.is_empty() {
        return (target < nodes.len()).then_some(target);
    }
    let mut row = 0;
    let mut index = 0;
    while index < nodes.len() {
        if index == target {
            return Some(row);
        }
        row += 1;
        index = advance(nodes, collapsed, index);
    }
    None
}

fn indices_for(nodes: &[DocNode], collapsed: &HashSet<NodeKey>, range: Range<usize>) -> Vec<usize> {
    if collapsed.is_empty() {
        return range.filter(|index| *index < nodes.len()).collect();
    }
    let mut found = Vec::with_capacity(range.end.saturating_sub(range.start));
    let mut index = 0;
    let mut row = 0;
    while index < nodes.len() && row < range.end {
        if row >= range.start {
            found.push(index);
        }
        row += 1;
        index = advance(nodes, collapsed, index);
    }
    found
}

fn advance(nodes: &[DocNode], collapsed: &HashSet<NodeKey>, index: usize) -> usize {
    let end = nodes[index].subtree_end as usize;
    if collapsed.contains(&nodes[index].key) && end > index {
        end
    } else {
        index + 1
    }
}

#[cfg(test)]
mod tests {
    use super::{NAME_MIN, reveal_offset, row_indent};

    #[test]
    fn deep_rows_keep_room_for_the_name() {
        // 浅い行は、深さどおりに字下げする。
        assert_eq!(row_indent(0, 240.0), 0.0);
        assert_eq!(row_indent(3, 240.0), 42.0);
        // 深い行は字下げを打ち切り、開閉の印と名前の幅を残す（深さ 30 は、前は 420 だった）。
        let fixed = super::BAND + super::EYE_W + super::TRI_W;
        for width in [160.0, 240.0, 420.0] {
            let deep = row_indent(30, width);
            assert!(deep + fixed + NAME_MIN <= width, "{width}: {deep}");
            assert!(row_indent(29, width) <= deep && deep <= row_indent(31, width));
        }
        // 名前の幅も取れないほど狭いときは、字下げしない。
        assert_eq!(row_indent(30, 40.0), 0.0);
    }

    #[test]
    fn fitted_list_does_not_move() {
        assert_eq!(reveal_offset(0.0, 200.0, 70.0, 2, 25.0, 22.0), None);
    }

    #[test]
    fn offscreen_row_moves_into_view_without_passing_the_end() {
        let offset = reveal_offset(0.0, 100.0, 1000.0, 10, 25.0, 22.0).expect("移動");
        assert!(offset < 250.0, "行を先頭へ送っています: {offset}");
        assert!(offset <= 900.0);
        assert!(250.0 >= offset - 1.0 && 272.0 <= offset + 100.0 + 1.0);

        let end = reveal_offset(0.0, 50.0, 120.0, 4, 25.0, 22.0).expect("末尾");
        assert!((end - 70.0).abs() < 0.01, "内容を超えています: {end}");

        assert_eq!(reveal_offset(50.0, 100.0, 1000.0, 3, 25.0, 22.0), None);
        let above = reveal_offset(200.0, 100.0, 1000.0, 1, 25.0, 22.0).expect("上");
        assert!((above - 25.0).abs() < 0.01);
    }
}
