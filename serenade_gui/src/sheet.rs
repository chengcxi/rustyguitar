//! Draws a measure of the song as standard notation and/or guitar tablature,
//! highlighting the note that is currently being played.
//!
//! Engraving conventions (treble clef sounding an octave below written pitch,
//! stems/beams, ledger lines, explicit accidentals, left-hand finger numbers)
//! follow standard classical-guitar practice.  All layout math lives in
//! `serenade_core::notation` so the headless preview renders identically.

use egui::{Align2, Color32, FontId, Pos2, Sense, Stroke, Ui, Vec2};
use serenade_tutor::model::Song;
use serenade_tutor::notation::{self, NoteValue};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Sheet,
    SheetAndTab,
}

pub struct DrawOpts {
    pub measure_idx: usize,
    pub current_event: usize,
    pub mode: ViewMode,
    /// None = not checked, Some(true) = played correctly, Some(false) = wrong.
    pub feedback: Option<bool>,
    /// Hide the floating note-name tag (quiz mode).
    pub hide: bool,
}

const TAB_STRINGS: [&str; 6] = ["e", "B", "G", "D", "A", "E"];

pub fn draw(ui: &mut Ui, song: &Song, opts: &DrawOpts) {
    let Some(measure) = song.measures.get(opts.measure_idx) else {
        return;
    };

    let include_tab = matches!(opts.mode, ViewMode::SheetAndTab);
    let height = if include_tab { 360.0 } else { 250.0 };
    let (response, painter) =
        ui.allocate_painter(Vec2::new(ui.available_width(), height), Sense::hover());
    let rect = response.rect;
    if rect.width() < 60.0 || rect.height() < 60.0 {
        return;
    }

    // ------------------------------------------------------------ geometry ---
    let gap = 13.0_f32; // staff space: distance between staff lines
    let staff_bottom = rect.top() + 150.0;
    let staff_top = staff_bottom - 4.0 * gap;
    let gline_y = staff_bottom - gap; // 2nd line from bottom: the G line
    let step_y = |step: i32| staff_bottom - step as f32 * gap / 2.0;

    let left = rect.left() + 104.0; // room for clef + time signature
    let right = rect.right() - 24.0;
    let (x0, x1) = (left + 10.0, right - 8.0);
    let usable = (x1 - x0).max(120.0);
    let len = measure.length().max(1.0);
    let x_at = |beat: f32| x0 + usable * (beat / len);

    let line_color = Color32::from_gray(130);
    let ink = Color32::from_gray(45);
    let bar_color = Color32::from_gray(60);
    let label_color = Color32::from_gray(100);
    let amber = Color32::from_rgb(232, 168, 32);

    let (head_rx, head_ry) = notation::head_radii();
    let (rx, ry) = (head_rx * gap, head_ry * gap);
    let stem_len = notation::stem_len() * gap;

    // ------------------------------------------------------ layout first ---
    let n = measure.events.len();
    let values: Vec<NoteValue> =
        measure.events.iter().map(|ev| notation::quantize(ev.dur)).collect();
    let starts: Vec<f32> = measure.events.iter().map(|ev| ev.start).collect();
    let steps: Vec<Vec<i32>> = measure
        .events
        .iter()
        .map(|ev| ev.notes.iter().map(|nt| notation::step_of_sounding(nt.midi)).collect())
        .collect();
    // Stem direction per event (beam groups share one direction).
    let mut dir_up = vec![false; n];
    let mut in_group = vec![false; n];
    for g in notation::beam_groups(&starts, &values) {
        if g.len() >= 2 {
            let all: Vec<i32> =
                g.iter().flat_map(|&i| steps[i].iter().copied()).collect();
            let up = notation::stem_up(&all);
            for &i in &g {
                dir_up[i] = up;
                in_group[i] = true;
            }
        }
    }
    for i in 0..n {
        if !in_group[i] && values[i].has_stem() {
            dir_up[i] = notation::stem_up(&steps[i]);
        }
    }
    // Horizontal head offsets for seconds (interval of a step within a chord).
    // Stem up: upper head of the pair goes right; stem down: lower goes left.
    let mut head_dx: Vec<Vec<f32>> = steps.iter().map(|s| vec![0.0; s.len()]).collect();
    for i in 0..n {
        let mut order: Vec<usize> = (0..steps[i].len()).collect();
        order.sort_by_key(|&k| steps[i][k]);
        for w in order.windows(2) {
            if steps[i][w[1]] - steps[i][w[0]] == 1 {
                if dir_up[i] {
                    head_dx[i][w[1]] = 2.0 * rx;
                } else {
                    head_dx[i][w[0]] = -2.0 * rx;
                }
            }
        }
    }
    // Stem tips (before beaming).
    let mut tip_y = vec![0.0_f32; n];
    for i in 0..n {
        if !values[i].has_stem() {
            continue;
        }
        let ys: Vec<f32> = steps[i].iter().map(|&s| step_y(s)).collect();
        let top = ys.iter().cloned().fold(f32::INFINITY, f32::min);
        let bot = ys.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
        tip_y[i] = if dir_up[i] { top - stem_len } else { bot + stem_len };
    }
    // Beam level-1 positions per group.
    let mut beam_y: Vec<Option<f32>> = vec![None; n];
    for g in notation::beam_groups(&starts, &values) {
        if g.len() < 2 {
            continue;
        }
        let up = dir_up[g[0]];
        let y = if up {
            g.iter().map(|&i| tip_y[i]).fold(f32::INFINITY, f32::min)
        } else {
            g.iter().map(|&i| tip_y[i]).fold(f32::NEG_INFINITY, f32::max)
        };
        for &i in &g {
            beam_y[i] = Some(y);
        }
    }

    let tab_top = staff_bottom + 66.0;
    let string_gap = 17.0_f32;
    let view_bottom =
        if include_tab { tab_top + 5.0 * string_gap + 14.0 } else { staff_bottom + 16.0 };

    // ------------------------------------------------- current-event band ---
    let cur_x = measure.events.get(opts.current_event).map(|ev| x_at(ev.start));
    if let Some(cx) = cur_x {
        painter.rect_filled(
            egui::Rect::from_min_max(
                Pos2::new(cx - 16.0, staff_top - 52.0),
                Pos2::new(cx + 16.0, view_bottom),
            ),
            4.0,
            Color32::from_rgba_unmultiplied(232, 168, 32, 46),
        );
    }

    // ------------------------------------------------------------- staff ---
    for i in 0..5 {
        let y = staff_bottom - i as f32 * gap;
        painter.line_segment(
            [Pos2::new(left, y), Pos2::new(right, y)],
            Stroke::new(1.2_f32, line_color),
        );
    }
    // Barlines (final barline on the last measure).
    painter.line_segment(
        [Pos2::new(left, staff_top), Pos2::new(left, staff_bottom)],
        Stroke::new(1.6_f32, bar_color),
    );
    if opts.measure_idx + 1 >= song.measures.len() {
        painter.line_segment(
            [Pos2::new(right - 7.0, staff_top), Pos2::new(right - 7.0, staff_bottom)],
            Stroke::new(1.4_f32, bar_color),
        );
        painter.rect_filled(
            egui::Rect::from_min_max(
                Pos2::new(right - 4.0, staff_top),
                Pos2::new(right + 1.0, staff_bottom),
            ),
            0.0,
            bar_color,
        );
    } else {
        painter.line_segment(
            [Pos2::new(right, staff_top), Pos2::new(right, staff_bottom)],
            Stroke::new(1.6_f32, bar_color),
        );
    }

    // -------------------------------------------------- clef + time sig ---
    let clef = notation::treble_clef();
    let map_clef = |(x, y): notation::Pt| Pos2::new(rect.left() + 30.0 + x * gap, gline_y + y * gap);
    let clef_stroke = Stroke::new(2.4_f32, Color32::from_gray(50));
    for path in [&clef.main, &clef.spiral, &clef.top_hook, &clef.tail] {
        painter.add(egui::Shape::line(path.iter().map(|&p| map_clef(p)).collect(), clef_stroke));
    }
    let (ts_top, ts_bot) = notation::parse_time_sig(&song.time_signature);
    let ts_x = rect.left() + 66.0;
    painter.text(
        Pos2::new(ts_x, staff_top + gap),
        Align2::CENTER_CENTER,
        ts_top.to_string(),
        FontId::proportional(22.0),
        ink,
    );
    painter.text(
        Pos2::new(ts_x, staff_bottom - gap),
        Align2::CENTER_CENTER,
        ts_bot.to_string(),
        FontId::proportional(22.0),
        ink,
    );

    // --------------------------------------------------------------- tab ---
    if include_tab {
        for i in 0..6 {
            let y = tab_top + i as f32 * string_gap;
            painter.line_segment(
                [Pos2::new(left, y), Pos2::new(right, y)],
                Stroke::new(1.2_f32, line_color),
            );
        }
        for (i, name) in TAB_STRINGS.iter().enumerate() {
            painter.text(
                Pos2::new(left - 14.0, tab_top + i as f32 * string_gap),
                Align2::RIGHT_CENTER,
                *name,
                FontId::proportional(14.0),
                label_color,
            );
        }
        for bx in [left, right] {
            painter.line_segment(
                [
                    Pos2::new(bx, tab_top - 6.0),
                    Pos2::new(bx, tab_top + 5.0 * string_gap + 6.0),
                ],
                Stroke::new(1.6_f32, bar_color),
            );
        }
    }

    // --------------------------------------------------------------- rests ---
    let durs: Vec<f32> = measure.events.iter().map(|ev| ev.dur).collect();
    for (beat, val) in notation::rests_for_gaps(&starts, &durs) {
        let x = x_at(beat);
        let mid = step_y(notation::MIDDLE_LINE_STEP);
        match val {
            NoteValue::Eighth => {
                let r = notation::eighth_rest();
                painter.add(egui::Shape::line(
                    r.slash.iter().map(|&(sx, sy)| Pos2::new(x + sx * gap, mid + sy * gap)).collect(),
                    Stroke::new(2.2_f32, ink),
                ));
                painter.circle_filled(
                    Pos2::new(x + r.dot.0 * gap, mid + r.dot.1 * gap),
                    r.dot_r * gap,
                    ink,
                );
            }
            NoteValue::Quarter => {
                painter.add(egui::Shape::line(
                    notation::quarter_rest()
                        .iter()
                        .map(|&(sx, sy)| Pos2::new(x + sx * gap, mid + sy * gap))
                        .collect(),
                    Stroke::new(2.2_f32, ink),
                ));
            }
            NoteValue::Half => {
                painter.rect_filled(
                    egui::Rect::from_center_size(Pos2::new(x, mid + 2.5), Vec2::new(11.0, 5.0)),
                    0.0,
                    ink,
                );
            }
            NoteValue::Whole => {
                let y = step_y(6);
                painter.rect_filled(
                    egui::Rect::from_center_size(Pos2::new(x, y - 2.5), Vec2::new(11.0, 5.0)),
                    0.0,
                    ink,
                );
            }
            _ => {}
        }
    }

    // -------------------------------------------------------------- events ---
    for (ei, ev) in measure.events.iter().enumerate() {
        let x = x_at(ev.start);
        let is_current = ei == opts.current_event;
        let color = note_color(is_current, opts.feedback);
        let up = dir_up[ei];
        let val = values[ei];

        // Head x positions (with second offsets).
        let hxs: Vec<f32> =
            ev.notes.iter().enumerate().map(|(k, _)| x + head_dx[ei][k]).collect();
        let stem_x = if up { x + rx - 1.0 } else { x - rx + 1.0 };

        // Ledger lines (short, per head).
        for (k, _) in ev.notes.iter().enumerate() {
            for ls in notation::ledger_steps(steps[ei][k]) {
                let y = step_y(ls);
                painter.line_segment(
                    [Pos2::new(hxs[k] - 11.0, y), Pos2::new(hxs[k] + 11.0, y)],
                    Stroke::new(1.4_f32, ink),
                );
            }
        }
        // Heads (open ring for half/whole, filled ellipse otherwise).
        let bg = ui.visuals().panel_fill;
        for (k, _) in ev.notes.iter().enumerate() {
            let c = Pos2::new(hxs[k], step_y(steps[ei][k]));
            draw_head(&painter, c, rx, ry, color, bg, val.open_head());
        }
        // Accidentals (♯), cascading left if stacked.
        let mut placed: Vec<(f32, f32)> = Vec::new(); // (y, x)
        for (k, note) in ev.notes.iter().enumerate() {
            if !notation::wants_sharp(note.midi) {
                continue;
            }
            let y = step_y(steps[ei][k]);
            let mut ax = hxs[k] - rx - 13.0;
            while placed.iter().any(|&(py, px)| (py - y).abs() < 15.0 && (px - ax).abs() < 13.0) {
                ax -= 13.0;
            }
            placed.push((y, ax));
            painter.text(
                Pos2::new(ax, y),
                Align2::CENTER_CENTER,
                "#",
                FontId::proportional(17.0),
                Color32::from_gray(60),
            );
        }
        // Left-hand finger numbers (1-4, 0 = open), like the printed sheet.
        for (k, note) in ev.notes.iter().enumerate() {
            let digit = if note.finger == "open" { "0" } else { note.finger.as_str() };
            if digit.is_empty() {
                continue;
            }
            let y = step_y(steps[ei][k]);
            let has_acc = notation::wants_sharp(note.midi);
            let fx = if has_acc { hxs[k] - rx - 30.0 } else { hxs[k] - rx - 9.0 };
            painter.text(
                Pos2::new(fx, y),
                Align2::RIGHT_CENTER,
                digit,
                FontId::proportional(12.0),
                Color32::from_gray(70),
            );
        }

        // Stems.
        if val.has_stem() {
            let ys: Vec<f32> = steps[ei].iter().map(|&s| step_y(s)).collect();
            let top = ys.iter().cloned().fold(f32::INFINITY, f32::min);
            let bot = ys.iter().cloned().fold(f32::NEG_INFINITY, f32::max);
            let end = beam_y[ei].unwrap_or(tip_y[ei]);
            let from = if up { top } else { bot };
            painter.line_segment(
                [Pos2::new(stem_x, from), Pos2::new(stem_x, end)],
                Stroke::new(1.8_f32, color),
            );
        }

        // Tablature fret numbers.
        if include_tab {
            for note in &ev.notes {
                let y = tab_top + (note.string - 1) as f32 * string_gap;
                if is_current {
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            Pos2::new(x - 12.0, y - 10.0),
                            Pos2::new(x + 12.0, y + 10.0),
                        ),
                        4.0,
                        Color32::from_rgba_unmultiplied(232, 168, 32, 90),
                    );
                }
                painter.text(
                    Pos2::new(x, y),
                    Align2::CENTER_CENTER,
                    note.fret.to_string(),
                    FontId::proportional(19.0),
                    if is_current { Color32::from_rgb(150, 100, 10) } else { ink },
                );
            }
        }
    }

    // -------------------------------------------------------- beams/flags ---
    for g in notation::beam_groups(&starts, &values) {
        if g.is_empty() {
            continue;
        }
        let up = dir_up[g[0]];
        if g.len() >= 2 {
            // Main beam across the whole group.
            let y = beam_y[g[0]].unwrap_or(tip_y[g[0]]);
            let xa = x_at(starts[g[0]]) + if up { rx - 1.0 } else { -(rx - 1.0) };
            let xb = x_at(starts[*g.last().unwrap()]) + if up { rx - 1.0 } else { -(rx - 1.0) };
            painter.rect_filled(
                egui::Rect::from_min_max(
                    Pos2::new(xa.min(xb) - 1.0, y - 2.6),
                    Pos2::new(xa.max(xb) + 1.0, y + 2.6),
                ),
                1.0,
                ink,
            );
            // Second beam for runs of sixteenths (inside = toward the heads).
            let y2 = if up { y + 10.0 } else { y - 10.0 };
            let mut run: Vec<usize> = Vec::new();
            let flush = |run: &mut Vec<usize>, painter: &egui::Painter| {
                if run.len() >= 2 {
                    let ra = x_at(starts[run[0]]) + if up { rx - 1.0 } else { -(rx - 1.0) };
                    let rb = x_at(starts[*run.last().unwrap()])
                        + if up { rx - 1.0 } else { -(rx - 1.0) };
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            Pos2::new(ra.min(rb) - 1.0, y2 - 2.2),
                            Pos2::new(ra.max(rb) + 1.0, y2 + 2.2),
                        ),
                        1.0,
                        ink,
                    );
                } else if run.len() == 1 {
                    // Hook stub toward the group interior.
                    let i = run[0];
                    let pos = g.iter().position(|&m| m == i).unwrap_or(0);
                    let dir = if pos + 1 < g.len() { 1.0 } else { -1.0 };
                    let sx = x_at(starts[i]) + if up { rx - 1.0 } else { -(rx - 1.0) };
                    painter.line_segment(
                        [Pos2::new(sx, y2), Pos2::new(sx + dir * 13.0, y2)],
                        Stroke::new(4.0_f32, ink),
                    );
                }
                run.clear();
            };
            for &i in &g {
                if values[i].beams() >= 2 {
                    run.push(i);
                } else if !run.is_empty() {
                    flush(&mut run, &painter);
                }
            }
            if !run.is_empty() {
                flush(&mut run, &painter);
            }
        } else {
            // Lone beamed note: flag hook(s) from the stem tip.
            let i = g[0];
            let sx = x_at(starts[i]) + if up { rx - 1.0 } else { -(rx - 1.0) };
            let ty = tip_y[i];
            for level in 0..values[i].beams() {
                let off = level as f32 * if up { 10.0 } else { -10.0 };
                painter.add(egui::Shape::line(
                    notation::flag_hook(up)
                        .iter()
                        .map(|&(hx, hy)| Pos2::new(sx + hx * gap, ty + off + hy * gap))
                        .collect(),
                    Stroke::new(2.4_f32, ink),
                ));
            }
        }
    }

    // ------------------------------------------- floating current-note tag ---
    if !opts.hide {
        if let (Some(cx), Some(ev)) = (cur_x, measure.events.get(opts.current_event)) {
            let names: Vec<&str> = ev.notes.iter().map(|nt| nt.name.as_str()).collect();
            let label = names.join(" + ");
            let galley = painter.layout_no_wrap(
                label.clone(),
                FontId::proportional(14.0),
                Color32::from_gray(40),
            );
            let size = galley.size() + Vec2::new(18.0, 10.0);
            let top = staff_top - 50.0 - size.y;
            let tag = egui::Rect::from_center_size(Pos2::new(cx, top + size.y / 2.0), size);
            painter.rect_filled(tag, 6.0, Color32::from_rgb(255, 244, 214));
            painter.rect_stroke(tag, 6.0, Stroke::new(1.2_f32, amber));
            painter.text(
                tag.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(14.0),
                Color32::from_gray(40),
            );
        }
    }

    // Measure heading.
    painter.text(
        Pos2::new(rect.left() + 6.0, rect.top() + 6.0),
        Align2::LEFT_TOP,
        format!("Measure {}", measure.num),
        FontId::proportional(16.0),
        label_color,
    );
}

/// Notehead: a filled ellipse, or an open ring (half/whole notes) punched
/// through ledger/staff lines with the background colour first.
fn draw_head(
    painter: &egui::Painter,
    c: Pos2,
    rx: f32,
    ry: f32,
    color: Color32,
    bg: Color32,
    open: bool,
) {
    let mut pts = Vec::with_capacity(25);
    for i in 0..24 {
        let a = i as f32 / 24.0 * std::f32::consts::TAU;
        pts.push(Pos2::new(c.x + rx * a.cos(), c.y + ry * a.sin()));
    }
    if open {
        painter.add(egui::Shape::convex_polygon(pts.clone(), bg, Stroke::NONE));
        let mut ring = pts;
        let first = ring[0];
        ring.push(first);
        painter.add(egui::Shape::line(ring, Stroke::new(2.4_f32, color)));
    } else {
        painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
    }
}

fn note_color(is_current: bool, feedback: Option<bool>) -> Color32 {
    if !is_current {
        Color32::from_gray(40)
    } else {
        match feedback {
            Some(true) => Color32::from_rgb(30, 160, 60),
            Some(false) => Color32::from_rgb(200, 40, 40),
            None => Color32::from_rgb(230, 160, 30),
        }
    }
}
