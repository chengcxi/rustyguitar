//! Headless preview renderer that mirrors the GUI's sheet/tab drawing.
//!
//!   render_preview <song.json> <out.png> [measure_index] [sheet|both]
//!
//! All layout math and glyph paths come from `serenade_tutor::notation` — the
//! same module the live GUI uses — so this PNG shows exactly what the app
//! draws (modulo rasterization).

use image::{Rgba, RgbaImage};
use serenade_tutor::model::Song;
use serenade_tutor::notation::{self, NoteValue};

// ------------------------------------------------------------------ drawing ---

struct Canvas {
    img: RgbaImage,
}

impl Canvas {
    fn new(w: u32, h: u32) -> Self {
        let mut img = RgbaImage::new(w, h);
        for p in img.pixels_mut() {
            *p = Rgba([250, 250, 248, 255]);
        }
        Canvas { img }
    }
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, w: f32, color: [u8; 4]) {
        let steps = ((x1 - x0).abs() + (y1 - y0).abs()).clamp(1.0, 8000.0) as i32;
        for i in 0..=steps {
            let t = i as f32 / steps as f32;
            self.dot(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t, w * 0.5, color);
        }
    }
    fn polyline(&mut self, pts: &[(f32, f32)], w: f32, color: [u8; 4]) {
        for a in pts.windows(2) {
            self.line(a[0].0, a[0].1, a[1].0, a[1].1, w, color);
        }
    }
    fn dot(&mut self, x: f32, y: f32, r: f32, color: [u8; 4]) {
        let (w, h) = self.img.dimensions();
        let r = r.max(0.8);
        let ri = r.ceil() as i32;
        for dy in -ri..=ri {
            for dx in -ri..=ri {
                let px = x.round() as i32 + dx;
                let py = y.round() as i32 + dy;
                if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
                    continue;
                }
                if ((dx * dx + dy * dy) as f32).sqrt() <= r {
                    self.img.put_pixel(px as u32, py as u32, Rgba(color));
                }
            }
        }
    }
    fn ellipse_filled(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, color: [u8; 4]) {
        let mut y = (cy - ry).floor() as i32;
        let y_end = (cy + ry).ceil() as i32;
        while y <= y_end {
            let t = (y as f32 - cy) / ry;
            if t.abs() <= 1.0 {
                let half = rx * (1.0 - t * t).sqrt();
                self.hspan(cx - half, cx + half, y as f32, color);
            }
            y += 1;
        }
    }
    fn ellipse_ring(&mut self, cx: f32, cy: f32, rx: f32, ry: f32, w: f32, color: [u8; 4]) {
        let steps = 64;
        for i in 0..steps {
            let a = i as f32 / steps as f32 * std::f32::consts::TAU;
            self.dot(cx + rx * a.cos(), cy + ry * a.sin(), w * 0.5, color);
        }
    }
    fn hspan(&mut self, x0: f32, x1: f32, y: f32, color: [u8; 4]) {
        let (w, h) = self.img.dimensions();
        let y = y.round() as i32;
        if y < 0 || y >= h as i32 {
            return;
        }
        let mut x = x0.round() as i32;
        let xe = x1.round() as i32;
        while x <= xe {
            if x >= 0 && x < w as i32 {
                self.img.put_pixel(x as u32, y as u32, Rgba(color));
            }
            x += 1;
        }
    }
    fn text(&mut self, x: f32, y: f32, text: &str, size: f32, color: [u8; 4]) {
        let mut cx = x;
        for ch in text.chars() {
            let ch = ch.to_ascii_uppercase();
            if let Some(g) = glyph(ch) {
                let sw = size / 7.0;
                for (gy, row) in g.iter().enumerate() {
                    for (gx, &b) in row.iter().enumerate() {
                        if b > 0 {
                            self.dot(cx + gx as f32 * sw, y + gy as f32 * sw, sw * 0.55, color);
                        }
                    }
                }
                cx += 6.0 * sw;
            }
        }
    }
    fn text_centered(&mut self, cx: f32, y: f32, text: &str, size: f32, color: [u8; 4]) {
        let w = text.chars().count() as f32 * 6.0 * size / 7.0;
        self.text(cx - w / 2.0, y, text, size, color);
    }
    fn rect_fill(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: [u8; 4]) {
        let mut y = y0.round() as i32;
        while y <= y1.round() as i32 {
            self.hspan(x0, x1, y as f32, color);
            y += 1;
        }
    }
}

// A tiny 5x7 bitmap font for the preview (avoids any dependency on a font file).
const fn g(rows35: &str) -> [[u8; 5]; 7] {
    let mut out = [[0u8; 5]; 7];
    let bytes = rows35.as_bytes();
    let mut i = 0;
    while i < bytes.len() && i < 35 {
        if bytes[i] == b'1' {
            out[i / 5][i % 5] = 1;
        }
        i += 1;
    }
    out
}

static FONT: &[(char, [[u8; 5]; 7])] = &[
    ('0', g("01110100011001110101110011000101110")),
    ('1', g("00100011000010000100001000010001110")),
    ('2', g("01110100010000100010001000100011111")),
    ('3', g("11110000010000101110000010000111110")),
    ('4', g("00010001100101010010111110001000010")),
    ('5', g("11111100001000011110000010000111110")),
    ('6', g("01110100001000011110100011000101110")),
    ('7', g("11111000010001000100010000100000100")),
    ('8', g("01110100011000101110100011000101110")),
    ('9', g("01110100011000101111000010000101110")),
    ('A', g("01110100011000111111100011000110001")),
    ('B', g("11110100011000111110100011000111110")),
    ('C', g("01111100001000010000100001000001111")),
    ('D', g("11110100011000110001100011000111110")),
    ('E', g("11111100001000011110100001000011111")),
    ('F', g("11111100001000011110100001000010000")),
    ('G', g("01111100001000010111100011000101111")),
    ('H', g("10001100011000111111100011000110001")),
    ('I', g("01110001000010000100001000010001110")),
    ('J', g("00111000100001000010000101000101100")),
    ('K', g("10001100101010011000101001001010001")),
    ('L', g("10000100001000010000100001000011111")),
    ('M', g("10001110111010110101100011000110001")),
    ('N', g("10001110011010110011100011000110001")),
    ('O', g("01110100011000110001100011000101110")),
    ('P', g("11110100011000111110100001000010000")),
    ('Q', g("01110100011000110001101011001001101")),
    ('R', g("11110100011000111110101001001010001")),
    ('S', g("01111100001000001110000010000111110")),
    ('T', g("11111001000010000100001000010000100")),
    ('U', g("10001100011000110001100011000101110")),
    ('V', g("10001100011000110001100010101000100")),
    ('W', g("10001100011000110101101011010110101")),
    ('X', g("10001100010101000100010101000110001")),
    ('Y', g("10001100010101000100001000010000100")),
    ('Z', g("11111000010001000100010001000011111")),
    (' ', g("00000000000000000000000000000000000")),
    ('-', g("00000000000000111110000000000000000")),
    ('+', g("00000001000010011111001000010000000")),
    ('#', g("01010010101111101010111110101001010")),
    ('.', g("00000000000000000000000000110001100")),
    (':', g("00000011000110000000011000110000000")),
    ('(', g("00010001000100001000010000010000010")),
    (')', g("01000001000001000010000100010001000")),
    ('/', g("00001000010001000100010001000010000")),
];

fn glyph(c: char) -> Option<&'static [[u8; 5]; 7]> {
    FONT.iter().find(|(ch, _)| *ch == c).map(|(_, gr)| gr)
}

// ------------------------------------------------------------------- render ---

fn render_measure(song: &Song, measure_idx: usize, include_tab: bool) -> RgbaImage {
    let measure = &song.measures[measure_idx];
    let w = 1200u32;
    let h = if include_tab { 430 } else { 300 };
    let mut c = Canvas::new(w, h);

    let gap = 14.0_f32;
    let staff_bottom = 170.0_f32;
    let staff_top = staff_bottom - 4.0 * gap;
    let gline_y = staff_bottom - gap;
    let step_y = |step: i32| staff_bottom - step as f32 * gap / 2.0;
    let left = 104.0_f32;
    let right = w as f32 - 24.0;
    let (x0, x1) = (left + 10.0, right - 8.0);
    let usable = x1 - x0;
    let len = measure.length().max(1.0);
    let x_at = |b: f32| x0 + usable * (b / len);

    let ink = [45u8, 45, 45, 255];
    let line_c = [130u8, 130, 130, 255];
    let gray = [110u8, 110, 110, 255];
    let amber = [200u8, 140, 20, 255];
    let band = [232u8, 200, 120, 255];

    let (hrx, hry) = notation::head_radii();
    let (rx, ry) = (hrx * gap, hry * gap);
    let stem_len = notation::stem_len() * gap;

    // Layout (same algorithm as the GUI).
    let n = measure.events.len();
    let values: Vec<NoteValue> =
        measure.events.iter().map(|ev| notation::quantize(ev.dur)).collect();
    let starts: Vec<f32> = measure.events.iter().map(|ev| ev.start).collect();
    let steps: Vec<Vec<i32>> = measure
        .events
        .iter()
        .map(|ev| ev.notes.iter().map(|nt| notation::step_of_sounding(nt.midi)).collect())
        .collect();
    let mut dir_up = vec![false; n];
    let mut in_group = vec![false; n];
    for g in notation::beam_groups(&starts, &values) {
        if g.len() >= 2 {
            let all: Vec<i32> = g.iter().flat_map(|&i| steps[i].iter().copied()).collect();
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
    let mut head_dx: Vec<Vec<f32>> = steps.iter().map(|s| vec![0.0; s.len()]).collect();
    for i in 0..n {
        let mut order: Vec<usize> = (0..steps[i].len()).collect();
        order.sort_by_key(|&k| steps[i][k]);
        for win in order.windows(2) {
            if steps[i][win[1]] - steps[i][win[0]] == 1 {
                if dir_up[i] {
                    head_dx[i][win[1]] = 2.0 * rx;
                } else {
                    head_dx[i][win[0]] = -2.0 * rx;
                }
            }
        }
    }
    let mut tip_y = vec![0.0_f32; n];
    for i in 0..n {
        if !values[i].has_stem() {
            continue;
        }
        let top = steps[i].iter().map(|&s| step_y(s)).fold(f32::INFINITY, f32::min);
        let bot = steps[i].iter().map(|&s| step_y(s)).fold(f32::NEG_INFINITY, f32::max);
        tip_y[i] = if dir_up[i] { top - stem_len } else { bot + stem_len };
    }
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

    // Current-event band (highlight event 0 like the GUI's start state).
    let cur = 0usize.min(n.saturating_sub(1));
    let cx = x_at(starts[cur]);
    c.rect_fill(cx - 16.0, staff_top - 52.0, cx + 16.0, h as f32 - 8.0, band);

    // Staff + barlines.
    for i in 0..5 {
        let y = staff_bottom - i as f32 * gap;
        c.line(left, y, right, y, 1.6, line_c);
    }
    c.line(left, staff_top, left, staff_bottom, 2.2, ink);
    c.line(right, staff_top, right, staff_bottom, 2.2, ink);

    // Clef (the real shared path) + time signature.
    let clef = notation::treble_clef();
    let map = |(x, y): (f32, f32)| (30.0 + x * gap, gline_y + y * gap);
    for path in [&clef.main, &clef.spiral, &clef.top_hook, &clef.tail] {
        let pts: Vec<(f32, f32)> = path.iter().map(|&p| map(p)).collect();
        c.polyline(&pts, 2.6, [60u8, 60, 60, 255]);
    }
    let (ts_top, ts_bot) = notation::parse_time_sig(&song.time_signature);
    c.text_centered(66.0, staff_top + gap - 11.0, &ts_top.to_string(), 22.0, ink);
    c.text_centered(66.0, staff_bottom - gap - 11.0, &ts_bot.to_string(), 22.0, ink);

    // Tab staff.
    let tab_top = staff_bottom + 66.0;
    let string_gap = 18.0_f32;
    let tab_names = ["E", "B", "G", "D", "A", "E"];
    if include_tab {
        for i in 0..6 {
            let y = tab_top + i as f32 * string_gap;
            c.line(left, y, right, y, 1.6, line_c);
            c.text(left - 30.0, y - 8.0, tab_names[i], 16.0, gray);
        }
        c.line(left, tab_top - 6.0, left, tab_top + 5.0 * string_gap + 6.0, 2.2, ink);
        c.line(right, tab_top - 6.0, right, tab_top + 5.0 * string_gap + 6.0, 2.2, ink);
    }

    // Rests.
    let durs: Vec<f32> = measure.events.iter().map(|ev| ev.dur).collect();
    for (beat, val) in notation::rests_for_gaps(&starts, &durs) {
        let x = x_at(beat);
        let mid = step_y(notation::MIDDLE_LINE_STEP);
        match val {
            NoteValue::Eighth => {
                let r = notation::eighth_rest();
                let pts: Vec<(f32, f32)> =
                    r.slash.iter().map(|&(sx, sy)| (x + sx * gap, mid + sy * gap)).collect();
                c.polyline(&pts, 2.4, ink);
                c.dot(x + r.dot.0 * gap, mid + r.dot.1 * gap, r.dot_r * gap, ink);
            }
            NoteValue::Quarter => {
                let pts: Vec<(f32, f32)> = notation::quarter_rest()
                    .iter()
                    .map(|&(sx, sy)| (x + sx * gap, mid + sy * gap))
                    .collect();
                c.polyline(&pts, 2.4, ink);
            }
            NoteValue::Half => {
                c.rect_fill(x - 6.0, mid, x + 6.0, mid + 5.0, ink);
            }
            NoteValue::Whole => {
                let y = step_y(6);
                c.rect_fill(x - 6.0, y - 5.0, x + 6.0, y, ink);
            }
            _ => {}
        }
    }

    // Events.
    for (ei, ev) in measure.events.iter().enumerate() {
        let x = x_at(ev.start);
        let is_current = ei == cur;
        let color = if is_current { amber } else { ink };
        let up = dir_up[ei];
        let val = values[ei];
        let hxs: Vec<f32> =
            ev.notes.iter().enumerate().map(|(k, _)| x + head_dx[ei][k]).collect();
        let stem_x = if up { x + rx - 1.0 } else { x - rx + 1.0 };

        for (k, _) in ev.notes.iter().enumerate() {
            for ls in notation::ledger_steps(steps[ei][k]) {
                let y = step_y(ls);
                c.line(hxs[k] - 12.0, y, hxs[k] + 12.0, y, 1.8, ink);
            }
        }
        for (k, _) in ev.notes.iter().enumerate() {
            let (hx, hy) = (hxs[k], step_y(steps[ei][k]));
            if val.open_head() {
                c.ellipse_ring(hx, hy, rx, ry, 2.6, color);
            } else {
                c.ellipse_filled(hx, hy, rx, ry, color);
            }
        }
        let mut placed: Vec<(f32, f32)> = Vec::new();
        for (k, note) in ev.notes.iter().enumerate() {
            if !notation::wants_sharp(note.midi) {
                continue;
            }
            let y = step_y(steps[ei][k]);
            let mut ax = hxs[k] - rx - 14.0;
            while placed.iter().any(|&(py, px)| (py - y).abs() < 16.0 && (px - ax).abs() < 14.0) {
                ax -= 14.0;
            }
            placed.push((y, ax));
            c.text(ax - 8.0, y - 9.0, "#", 18.0, [70u8, 70, 70, 255]);
        }
        for (k, note) in ev.notes.iter().enumerate() {
            let digit = if note.finger == "open" { "0" } else { note.finger.as_str() };
            if digit.is_empty() {
                continue;
            }
            let y = step_y(steps[ei][k]);
            let fx = if notation::wants_sharp(note.midi) {
                hxs[k] - rx - 32.0
            } else {
                hxs[k] - rx - 10.0
            };
            c.text(fx - 6.0, y - 7.0, digit, 13.0, [80u8, 80, 80, 255]);
        }
        if val.has_stem() {
            let top = steps[ei].iter().map(|&s| step_y(s)).fold(f32::INFINITY, f32::min);
            let bot = steps[ei].iter().map(|&s| step_y(s)).fold(f32::NEG_INFINITY, f32::max);
            let end = beam_y[ei].unwrap_or(tip_y[ei]);
            let from = if up { top } else { bot };
            c.line(stem_x, from, stem_x, end, 2.0, color);
        }
        if include_tab {
            for note in &ev.notes {
                let y = tab_top + (note.string - 1) as f32 * string_gap;
                if is_current {
                    c.rect_fill(x - 12.0, y - 10.0, x + 12.0, y + 10.0, [255u8, 236, 190, 255]);
                }
                c.text(
                    x - 6.0,
                    y - 8.0,
                    &note.fret.to_string(),
                    19.0,
                    if is_current { [150u8, 100, 10, 255] } else { ink },
                );
            }
        }
    }

    // Beams / flags.
    for g in notation::beam_groups(&starts, &values) {
        if g.is_empty() {
            continue;
        }
        let up = dir_up[g[0]];
        let soff = if up { rx - 1.0 } else { -(rx - 1.0) };
        if g.len() >= 2 {
            let y = beam_y[g[0]].unwrap_or(tip_y[g[0]]);
            let xa = x_at(starts[g[0]]) + soff;
            let xb = x_at(starts[*g.last().unwrap()]) + soff;
            c.rect_fill(xa.min(xb) - 1.0, y - 2.8, xa.max(xb) + 1.0, y + 2.8, ink);
            let y2 = if up { y + 10.0 } else { y - 10.0 };
            let mut run: Vec<usize> = Vec::new();
            for &i in &g {
                if values[i].beams() >= 2 {
                    run.push(i);
                } else if !run.is_empty() {
                    draw_run(&mut c, &run, &g, &starts, &x_at, soff, y2, ink);
                    run.clear();
                }
            }
            if !run.is_empty() {
                draw_run(&mut c, &run, &g, &starts, &x_at, soff, y2, ink);
            }
        } else {
            let i = g[0];
            let sx = x_at(starts[i]) + soff;
            let ty = tip_y[i];
            for level in 0..values[i].beams() {
                let off = level as f32 * if up { 10.0 } else { -10.0 };
                let pts: Vec<(f32, f32)> = notation::flag_hook(up)
                    .iter()
                    .map(|&(hx, hy)| (sx + hx * gap, ty + off + hy * gap))
                    .collect();
                c.polyline(&pts, 2.6, ink);
            }
        }
    }

    // Floating tag for the current chord.
    if let Some(ev) = measure.events.get(cur) {
        let label = ev.notes.iter().map(|nt| nt.name.as_str()).collect::<Vec<_>>().join(" + ");
        c.text_centered(cx, staff_top - 50.0 - 18.0, &label, 15.0, [120u8, 80, 0, 255]);
    }

    c.text(
        10.0,
        6.0,
        &format!(
            "MEASURE {}   {}  /  {} ({} EVENTS)",
            measure.num,
            song.key.to_ascii_uppercase(),
            song.time_signature,
            measure.events.len()
        ),
        15.0,
        [70u8, 70, 70, 255],
    );
    c.img
}

#[allow(clippy::too_many_arguments)]
fn draw_run(
    c: &mut Canvas,
    run: &[usize],
    g: &[usize],
    starts: &[f32],
    x_at: &dyn Fn(f32) -> f32,
    soff: f32,
    y2: f32,
    ink: [u8; 4],
) {
    if run.len() >= 2 {
        let ra = x_at(starts[run[0]]) + soff;
        let rb = x_at(starts[*run.last().unwrap()]) + soff;
        c.rect_fill(ra.min(rb) - 1.0, y2 - 2.4, ra.max(rb) + 1.0, y2 + 2.4, ink);
    } else if run.len() == 1 {
        let i = run[0];
        let pos = g.iter().position(|&m| m == i).unwrap_or(0);
        let dir = if pos + 1 < g.len() { 1.0 } else { -1.0 };
        let sx = x_at(starts[i]) + soff;
        c.line(sx, y2, sx + dir * 13.0, y2, 4.0, ink);
    }
}

fn main() -> Result<(), anyhow::Error> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: render_preview <song.json> <out.png> [measure_index] [sheet|both]");
        std::process::exit(2);
    }
    let json = std::fs::read_to_string(&args[1])?;
    let song = Song::from_json(&json)?;
    let out = args[2].clone();
    let measure: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(0);
    let include_tab = args.get(4).map(|s| s != "sheet").unwrap_or(true);

    let img = render_measure(&song, measure, include_tab);
    img.save(&out)?;
    println!("wrote {out} (measure index {measure}, sheet+tab={include_tab})");
    Ok(())
}
