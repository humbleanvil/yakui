//! CPU-only real-widget cost probe. No GPU, virtualization or allocator claims.
//! Run in release mode; --unkeyed provides a same-source positional control.
//! --scoped indexes the entire live DOM as a worst-case exclusive input subtree.
use std::{hint::black_box, time::Instant};
use yakui::{context, widgets, Constraints, Vec2, Yakui};

fn stats(samples: &mut [u128]) -> String {
    samples.sort_unstable();
    format!(
        "[{}, {}, {}]",
        samples[samples.len() / 2],
        samples[samples.len() * 95 / 100],
        samples[samples.len() - 1]
    )
}
fn build(ui: &mut Yakui, order: &[u64], keyed: bool) {
    ui.start();
    yakui::column(|| {
        yakui::label("independently identified rows");
        yakui::constrained(Constraints::tight(Vec2::new(800., 600.)), || {
            widgets::Scrollable::vertical().show(|| {
                yakui::column(|| {
                    for &key in order {
                        let props = widgets::Button::styled(format!("entry {key}"));
                        let dom = context::dom();
                        if keyed {
                            black_box(dom.do_widget_keyed::<widgets::ButtonWidget>(key, props));
                        } else {
                            black_box(dom.do_widget::<widgets::ButtonWidget>(props));
                        }
                    }
                });
            });
        });
    });
}
fn main() {
    eprintln!("compiled manifest: {}", env!("CARGO_MANIFEST_DIR"));
    let keyed = !std::env::args().any(|a| a == "--unkeyed");
    let scoped = std::env::args().any(|a| a == "--scoped");
    for n in [64, 256, 1024, 4096] {
        for churn in [false, true] {
            let mut ui = Yakui::new();
            ui.set_surface_size(Vec2::new(960., 720.));
            ui.set_paint_limit(yakui::paint::PaintLimits {
                max_texture_size_1d: 8192,
                max_texture_size_2d: 8192,
                max_texture_size_3d: 2048,
            });
            let mut order: Vec<u64> = (0..n as u64).collect();
            let mut builds = Vec::new();
            let mut layouts = Vec::new();
            let mut paints = Vec::new();
            let mut peak_nodes = 0;
            let mut peak_texture = 0;
            let frames = if n == 4096 { 60 } else { 180 };
            let warmup = 20;
            for frame in 0..frames {
                if churn && frame % 3 == 0 {
                    order.reverse();
                    order.pop();
                    order.insert(0, n as u64 + frame as u64);
                }
                let t = Instant::now();
                build(&mut ui, &order, keyed);
                let b = t.elapsed().as_micros();
                let t = Instant::now();
                ui.finish();
                if scoped && frame == 0 {
                    ui.set_input_scope(Some(ui.dom().root())).unwrap();
                }
                let l = t.elapsed().as_micros();
                let t = Instant::now();
                let paint = ui.paint();
                let p = t.elapsed().as_micros();
                let bytes: usize = paint.textures().iter().map(|(_, t)| t.data().len()).sum();
                peak_texture = peak_texture.max(bytes);
                peak_nodes = peak_nodes.max(ui.dom().len());
                if frame >= warmup {
                    builds.push(b);
                    layouts.push(l);
                    paints.push(p);
                }
                assert_eq!(ui.dom().len(), ui.layout_dom().len());
            }
            build(&mut ui, &[], keyed);
            ui.finish();
            let retired = peak_nodes - ui.dom().len();
            ui.set_input_scope(None).unwrap();
            assert!(ui.dom().len() < 10);
            assert_eq!(ui.dom().len(), ui.layout_dom().len());
            println!("{{\"n\":{n},\"keyed\":{keyed},\"scoped\":{scoped},\"churn\":{churn},\"samples\":{},\"build_us_p50_p95_max\":{},\"finish_layout_us_p50_p95_max\":{},\"cpu_paint_us_p50_p95_max\":{},\"peak_nodes\":{peak_nodes},\"retired_nodes\":{retired},\"final_nodes\":{},\"peak_cpu_texture_bytes\":{peak_texture},\"widget_id_bytes\":{},\"dom_node_record_bytes\":{}}}",builds.len(),stats(&mut builds),stats(&mut layouts),stats(&mut paints),ui.dom().len(),std::mem::size_of::<yakui::WidgetId>(),std::mem::size_of::<yakui::dom::DomNode>());
        }
    }
}
