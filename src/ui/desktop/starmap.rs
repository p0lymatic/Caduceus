use super::*;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::TAU;

const MAX_NODES: usize = 240;

#[derive(Clone, Deserialize)]
struct Node {
    id: String,
    label: String,
    kind: String,
    category: String,
    timestamp: Option<f64>,
    #[serde(default)]
    pinned: bool,
}

#[derive(Deserialize)]
struct Edge {
    source: String,
    target: String,
}

#[derive(Deserialize)]
struct Graph {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
}

struct Layout {
    nodes: Vec<Node>,
    points: Vec<(f64, f64)>,
    edges: Vec<(usize, usize)>,
    omitted: usize,
}

impl Layout {
    fn new(mut graph: Graph) -> Self {
        graph
            .nodes
            .retain(|n| !n.id.is_empty() && matches!(n.kind.as_str(), "skill" | "memory"));
        graph.nodes.sort_by(|a, b| {
            a.timestamp
                .unwrap_or_default()
                .total_cmp(&b.timestamp.unwrap_or_default())
                .then_with(|| a.id.cmp(&b.id))
        });
        let omitted = graph.nodes.len().saturating_sub(MAX_NODES);
        let nodes = graph.nodes.split_off(omitted);
        let indices = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| (n.id.as_str(), i))
            .collect::<HashMap<_, _>>();
        let mut edges = graph
            .edges
            .iter()
            .filter_map(|edge| {
                Some((
                    *indices.get(edge.source.as_str())?,
                    *indices.get(edge.target.as_str())?,
                ))
            })
            .filter(|(a, b)| a != b)
            .collect::<Vec<_>>();
        edges.sort_unstable();
        edges.dedup();
        let mut counts = BTreeMap::<&str, usize>::new();
        for n in &nodes {
            *counts.entry(&n.category).or_default() += 1;
        }
        let mut angle = 0.;
        let ranges = counts
            .iter()
            .map(|(&category, &count)| {
                let from = angle;
                let span = count as f64 * TAU / nodes.len().max(1) as f64;
                angle += span;
                (category, (from, span))
            })
            .collect::<BTreeMap<_, _>>();
        let points = nodes
            .iter()
            .enumerate()
            .map(|(i, node)| {
                let (origin, angle) = ranges[node.category.as_str()];
                let spiral = (i as f64 * 0.618_033_988_75 + 0.5).fract();
                let theta = origin + angle * (0.10 + 0.80 * spiral);
                let r = 0.14 + (i as f64 / nodes.len().max(1) as f64).sqrt() * 0.71;
                (theta.cos() * r, theta.sin() * r)
            })
            .collect();
        Self {
            nodes,
            points,
            edges,
            omitted,
        }
    }

    fn location(&self, index: usize, w: f64, h: f64) -> (f64, f64) {
        let (x, y) = self.points[index];
        let radius = w.min(h) / 2.;
        (w / 2. + x * radius, h / 2. + y * radius)
    }
}

pub(super) fn show(p: &Page) {
    p.load_typed(
        |api| async move {
            let value = api.get("/api/learning/graph").await?;
            let graph: Graph = serde_json::from_value(value)
                .map_err(|_| "Hermes did not return a learning graph")?;
            Ok(Layout::new(graph))
        },
        |p, graph| render(p, graph),
    );
}

fn render(p: &Page, view: &Layout) {
    let l = p.l;
    if view.nodes.is_empty() {
        p.empty("starred-symbolic", Route::Starmap.label(l), l.t(
            "У этого профиля пока нет сохранённых воспоминаний или освоенных навыков.",
            "This profile has no saved memories or learned skills yet.",
            "Für dieses Profil gibt es noch keine gespeicherten Erinnerungen oder erlernten Skills.",
        ));
        return;
    }
    let skills = view.nodes.iter().filter(|n| n.kind == "skill").count();
    let memories = view.nodes.len() - skills;
    let stats = format!(
        "{} · {skills}   {} · {memories}   {} · {}",
        l.t("Навыки", "Skills", "Skills"),
        l.t("Память", "Memories", "Erinnerungen"),
        l.t("Связи", "Links", "Verbindungen"),
        view.edges.len()
    );
    p.append(&heading(&stats));
    p.append(&caption(l.t(
        "Выберите узел на карте или в списке ниже.",
        "Choose a node on the map or in the list below.",
        "Wähle einen Knoten auf der Karte oder in der Liste darunter.",
    )));
    if view.omitted > 0 {
        p.append(&caption(l.t(
            "Показаны только последние элементы.",
            "Only the most recent items are shown.",
            "Nur die neuesten Einträge werden angezeigt.",
        )));
    }
    let graph = Rc::new(Layout {
        nodes: view.nodes.clone(),
        points: view.points.clone(),
        edges: view.edges.clone(),
        omitted: view.omitted,
    });
    let count = Rc::new(Cell::new(graph.nodes.len()));
    let drawing = gtk4::DrawingArea::builder()
        .content_height(320)
        .hexpand(true)
        .css_classes(["card"])
        .build();
    let model = graph.clone();
    let visible = count.clone();
    drawing.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let size = w.min(h) / 2.;
        cr.set_source_rgb(0.055, 0.075, 0.13);
        let _ = cr.paint();
        cr.set_line_width(1.);
        for ring in [0.26, 0.48, 0.7, 0.9] {
            cr.set_source_rgba(0.57, 0.67, 0.93, 0.16);
            cr.arc(w / 2., h / 2., size * ring, 0., TAU);
            let _ = cr.stroke();
        }
        let count = visible.get().min(model.nodes.len());
        cr.set_source_rgba(0.55, 0.69, 0.97, 0.26);
        for &(from, to) in &model.edges {
            if from >= count || to >= count {
                continue;
            }
            let a = model.location(from, w, h);
            let b = model.location(to, w, h);
            cr.move_to(a.0, a.1);
            cr.line_to(b.0, b.1);
        }
        let _ = cr.stroke();
        for (i, node) in model.nodes.iter().take(count).enumerate() {
            let (x, y) = model.location(i, w, h);
            if node.kind == "memory" {
                cr.set_source_rgb(0.84, 0.65, 0.99);
            } else {
                cr.set_source_rgb(0.48, 0.79, 1.);
            }
            cr.arc(x, y, if node.pinned { 7. } else { 4.8 }, 0., TAU);
            let _ = cr.fill();
            if node.pinned {
                cr.set_source_rgba(1., 1., 1., 0.54);
                cr.arc(x, y, 10., 0., TAU);
                let _ = cr.stroke();
            }
        }
        let _ = cr.status();
    });
    let click = gtk4::GestureClick::new();
    click.set_button(1);
    let list = p.clone();
    let selected = graph.clone();
    let shown = count.clone();
    click.connect_released(move |gesture, _, x, y| {
        let Some(w) = gesture.widget() else { return };
        let (w, h) = (w.width() as f64, w.height() as f64);
        let nearest = (0..shown.get())
            .map(|i| {
                let (a, b) = selected.location(i, w, h);
                (i, (a - x).powi(2) + (b - y).powi(2))
            })
            .filter(|(_, r)| *r <= 14_f64.powi(2))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        if let Some((i, _)) = nearest {
            detail(&list, &selected.nodes[i]);
        }
    });
    drawing.add_controller(click);
    p.append(&drawing);
    if graph.nodes.len() > 1 {
        let range = gtk4::Scale::with_range(
            gtk4::Orientation::Horizontal,
            1.,
            graph.nodes.len() as f64,
            1.,
        );
        range.set_value(graph.nodes.len() as f64);
        range.set_draw_value(false);
        let axis = caption(l.t(
            "Временная шкала · от ранних к поздним",
            "Timeline · oldest to newest",
            "Zeitleiste · von alt nach neu",
        ));
        axis.set_mnemonic_widget(Some(&range));
        p.append(&axis);
        let weak = drawing.downgrade();
        range.connect_value_changed(move |range| {
            count.set(range.value().round() as usize);
            if let Some(drawing) = weak.upgrade() {
                drawing.queue_draw();
            }
        });
        p.append(&range);
    }

    let mut list = Vec::new();
    for node in graph.nodes.iter().rev() {
        let kind = if node.kind == "memory" {
            l.t("Память", "Memory", "Erinnerung")
        } else {
            l.t("Навык", "Skill", "Skill")
        };
        let date = timestamp(&json!(node.timestamp));
        let row = item(
            if node.kind == "memory" {
                "document-open-recent-symbolic"
            } else {
                "accessories-dictionary-symbolic"
            },
            &node.label,
            &format!("{kind} · {date}"),
        );
        let open = icon(
            "document-open-symbolic",
            l.t("Открыть узел", "Open node", "Knoten öffnen"),
        );
        let (page, node) = (p.clone(), node.clone());
        let search = format!("{} {kind} {}", node.label, node.category);
        open.connect_clicked(move |_| detail(&page, &node));
        row.append(&open);
        list.push((search, row));
    }
    p.searchable(list);
}

fn detail(parent: &Page, node: &Node) {
    let p = parent.child(&node.label);
    let l = p.l;
    let id = node.id.clone();
    let kind = node.kind.clone();
    let route = format!("/api/learning/node?id={}", enc(&id));
    let parent = parent.clone();
    let remove = icon("user-trash-symbolic", tr(l, "delete"));
    let list = parent.clone();
    let key = id.clone();
    let name = node.label.clone();
    p.action(&remove, move |p| {
        let (id, name, list) = (key.clone(), name.clone(), list.clone());
        async move {
            if p.confirm(tr(l, "delete"), &name).await {
                let v = p
                    .api
                    .json(
                        reqwest::Method::DELETE,
                        "/api/learning/node",
                        Some(json!({"id":id})),
                    )
                    .await?;
                if v["ok"] != true {
                    return Err("Hermes did not confirm the removal".into());
                }
                p.close();
                list.refresh();
            }
            Ok(())
        }
    });
    p.header(&remove);
    let fetch = route.clone();
    p.load(move |api| {
        let (route, kind) = (fetch.clone(), kind.clone());
        async move {
            let response = api.get(&route).await?;
            if !response["content"].is_string() || response["kind"] != kind {
                return Err("Hermes did not return the selected learning item".into());
            }
            Ok(response)
        }
    }, move |p, result| {
        let mut form = Form::new(p);
        let original = txt(result, "content").to_owned();
        form.multi("content", l.t("Содержимое", "Content", "Inhalt"), &original);
        let (parent, id, route) = (parent.clone(), id.clone(), route.clone());
        form.submit(tr(l, "save"), move |p, data, changes| {
            let (parent, id, route, original) = (parent.clone(), id.clone(), route.clone(), original.clone());
            async move {
                if changes.as_object().is_some_and(|o| o.is_empty()) {
                    p.close();
                    return Ok(());
                }
                let content = txt(&data, "content").trim();
                if content.is_empty() || content.len() > 512 * 1024 {
                    return Err(l.t("Проверьте содержимое и размер записи.", "Check the content and size of the entry.", "Prüfe Inhalt und Größe des Eintrags.").into());
                }
                if p.api.get(&route).await?["content"] != original {
                    return Err(l.t("Запись изменилась. Скопируйте правки и откройте её заново.", "The entry changed. Copy your edits and reopen it.", "Der Eintrag wurde geändert. Kopiere deine Änderungen und öffne ihn neu.").into());
                }
                let reply = p.api.put("/api/learning/node", json!({"id":id,"content":content})).await?;
                if reply["ok"] != true { return Err("Hermes did not confirm the edit".into()); }
                p.close();
                parent.refresh();
                Ok(())
            }
        });
    });
}

#[test]
fn graph_layout_skips_unknown_edges_and_keeps_real_node_ids() {
    let graph = serde_json::from_value(json!({
        "nodes":[
            {"id":"old","label":"A","kind":"skill","category":"tools","timestamp":1},
            {"id":"new","label":"B","kind":"memory","category":"memory","timestamp":2}
        ],
        "edges":[{"source":"old","target":"new"},{"source":"old","target":"missing"}]
    }))
    .unwrap();
    let layout = Layout::new(graph);
    assert_eq!(layout.edges, [(0, 1)]);
    assert_eq!(layout.nodes[1].id, "new");
    let (a, b) = (
        layout.location(0, 480., 300.),
        layout.location(1, 480., 300.),
    );
    assert_ne!(a, b);
    for (x, y) in [a, b] {
        assert!((0. ..=480.).contains(&x) && (0. ..=300.).contains(&y));
    }
}
