//! Turns a `Window` into quads cut from its 128x128 skin.
//!
//! Skin layout: the top-left 64x64 is the stretched background and the 64x64
//! below it a tiled overlay. The top-right 64x64 is the frame (16 px corners,
//! edges between them) with scroll arrows in its middle. Below that are the
//! 32x32 cursor and the 2x2 block of 16 px pause-sign frames.

use crate::scene::{Quad, TexId};

#[derive(Clone, Debug)]
pub struct WindowParams {
    pub key: u64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub skin: TexId,
    pub contents: TexId,
    pub contents_size: [f32; 2],
    pub cursor: [f32; 4],
    pub ox: f32,
    pub oy: f32,
    pub padding: f32,
    pub padding_bottom: f32,
    /// All opacities are 0..1.
    pub opacity: f32,
    pub back_opacity: f32,
    pub contents_opacity: f32,
    pub openness: f32,
    pub tone: [f32; 4],
    pub cursor_opacity: f32,
    pub pause: bool,
    pub pause_frame: u32,
    pub arrows: bool,
    pub clip: [f32; 4],
}

fn intersect(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
}

/// Nine-slice: corners keep their size, edges and centre stretch.
fn nine(tex: TexId, src: [f32; 4], dst: [f32; 4], m: f32, clip: [f32; 4], opacity: f32, out: &mut Vec<Quad>) {
    let m = m.min(dst[2] / 2.0).min(dst[3] / 2.0);
    let sx = [src[0], src[0] + m, src[0] + src[2] - m];
    let sy = [src[1], src[1] + m, src[1] + src[3] - m];
    let sw = [m, src[2] - 2.0 * m, m];
    let sh = [m, src[3] - 2.0 * m, m];
    let dx = [dst[0], dst[0] + m, dst[0] + dst[2] - m];
    let dy = [dst[1], dst[1] + m, dst[1] + dst[3] - m];
    let dw = [m, dst[2] - 2.0 * m, m];
    let dh = [m, dst[3] - 2.0 * m, m];
    for j in 0..3 {
        for i in 0..3 {
            if dw[i] <= 0.0 || dh[j] <= 0.0 {
                continue;
            }
            let mut q = Quad::image(tex, [sx[i], sy[j], sw[i], sh[j]], [dx[i], dy[j], dw[i], dh[j]], clip);
            q.opacity = opacity;
            out.push(q);
        }
    }
}

pub fn window_quads(p: &WindowParams, out: &mut Vec<Quad>) {
    if p.skin == 0 || p.w <= 0.0 || p.h <= 0.0 || p.openness <= 0.0 {
        return;
    }
    let first = out.len();
    // Opening and closing squash the window towards its vertical centre.
    let h = (p.h * p.openness).round();
    let y = p.y + ((p.h - h) / 2.0).floor();
    let (x, w) = (p.x, p.w);

    if h > 4.0 && w > 4.0 {
        let inner = [x + 2.0, y + 2.0, w - 4.0, h - 4.0];
        let back = p.opacity * p.back_opacity;
        let mut q = Quad::image(p.skin, [0.0, 0.0, 64.0, 64.0], inner, p.clip);
        q.opacity = back;
        q.tone = p.tone;
        out.push(q);
        let mut q = Quad::image(p.skin, [0.0, 64.0, 64.0, 64.0], inner, p.clip);
        q.wrap = Some([0.0, 0.0]);
        q.opacity = back;
        q.tone = p.tone;
        out.push(q);
    }

    // Frame: nine-slice with tiled edges.
    let m = 16.0f32.min(w / 2.0).min(h / 2.0);
    let corners = [
        ([64.0, 0.0], [x, y]),
        ([128.0 - m, 0.0], [x + w - m, y]),
        ([64.0, 64.0 - m], [x, y + h - m]),
        ([128.0 - m, 64.0 - m], [x + w - m, y + h - m]),
    ];
    for (s, d) in corners {
        let mut q = Quad::image(p.skin, [s[0], s[1], m, m], [d[0], d[1], m, m], p.clip);
        q.opacity = p.opacity;
        out.push(q);
    }
    let edges = [
        ([80.0, 0.0, 32.0, m], [x + m, y, w - 2.0 * m, m]),
        ([80.0, 64.0 - m, 32.0, m], [x + m, y + h - m, w - 2.0 * m, m]),
        ([64.0, 16.0, m, 32.0], [x, y + m, m, h - 2.0 * m]),
        ([128.0 - m, 16.0, m, 32.0], [x + w - m, y + m, m, h - 2.0 * m]),
    ];
    for (s, d) in edges {
        if d[2] > 0.0 && d[3] > 0.0 {
            let mut q = Quad::image(p.skin, s, d, p.clip);
            q.wrap = Some([0.0, 0.0]);
            q.opacity = p.opacity;
            out.push(q);
        }
    }

    // Contents, cursor and arrows only exist once the window is fully open.
    if p.openness >= 1.0 {
        let area = [
            x + p.padding,
            y + p.padding,
            w - 2.0 * p.padding,
            h - p.padding - p.padding_bottom,
        ];
        let inside = intersect(area, p.clip);
        if p.cursor[2] > 0.0 && p.cursor[3] > 0.0 && p.cursor_opacity > 0.0 {
            let dst = [
                area[0] + p.cursor[0] - p.ox,
                area[1] + p.cursor[1] - p.oy,
                p.cursor[2],
                p.cursor[3],
            ];
            nine(p.skin, [64.0, 64.0, 32.0, 32.0], dst, 4.0, inside, p.cursor_opacity * p.contents_opacity, out);
        }
        if p.contents != 0 && p.contents_opacity > 0.0 {
            let [cw, ch] = p.contents_size;
            let mut q = Quad::image(
                p.contents,
                [0.0, 0.0, cw, ch],
                [area[0] - p.ox, area[1] - p.oy, cw, ch],
                inside,
            );
            q.opacity = p.contents_opacity;
            out.push(q);
        }
        if p.arrows {
            let (cx, cy) = (x + w / 2.0, y + h / 2.0);
            let [cw, ch] = p.contents_size;
            let mut arrow = |src: [f32; 4], dx: f32, dy: f32| {
                let mut q = Quad::image(p.skin, src, [dx, dy, src[2], src[3]], p.clip);
                q.opacity = p.opacity;
                out.push(q);
            };
            if p.oy > 0.0 {
                arrow([88.0, 16.0, 16.0, 8.0], cx - 8.0, y + 4.0);
            }
            if ch - p.oy > area[3] {
                arrow([88.0, 40.0, 16.0, 8.0], cx - 8.0, y + h - 12.0);
            }
            if p.ox > 0.0 {
                arrow([80.0, 24.0, 8.0, 16.0], x + 4.0, cy - 8.0);
            }
            if cw - p.ox > area[2] {
                arrow([104.0, 24.0, 8.0, 16.0], x + w - 12.0, cy - 8.0);
            }
        }
        if p.pause {
            let f = p.pause_frame % 4;
            let src = [96.0 + 16.0 * (f % 2) as f32, 64.0 + 16.0 * (f / 2) as f32, 16.0, 16.0];
            let mut q = Quad::image(p.skin, src, [x + w / 2.0 - 8.0, y + h - 16.0, 16.0, 16.0], p.clip);
            q.opacity = p.opacity;
            out.push(q);
        }
    }

    // Give every part a key derived from the window's so the whole window
    // moves smoothly as one.
    for (i, q) in out[first..].iter_mut().enumerate() {
        q.key = p.key.wrapping_mul(64).wrapping_add(i as u64 + 1) | (1 << 62);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> WindowParams {
        WindowParams {
            key: 7,
            x: 10.0,
            y: 20.0,
            w: 200.0,
            h: 100.0,
            skin: 1,
            contents: 2,
            contents_size: [176.0, 76.0],
            cursor: [0.0, 0.0, 176.0, 24.0],
            ox: 0.0,
            oy: 0.0,
            padding: 12.0,
            padding_bottom: 12.0,
            opacity: 1.0,
            back_opacity: 0.75,
            contents_opacity: 1.0,
            openness: 1.0,
            tone: [0.0; 4],
            cursor_opacity: 1.0,
            pause: false,
            pause_frame: 0,
            arrows: true,
            clip: [0.0, 0.0, 640.0, 480.0],
        }
    }

    #[test]
    fn open_window_has_back_frame_cursor_and_contents() {
        let mut out = Vec::new();
        window_quads(&params(), &mut out);
        // 2 background, 4 corners, 4 edges, 9 cursor slices, 1 contents.
        assert_eq!(out.len(), 20);
        let contents = out.iter().find(|q| q.tex == 2).unwrap();
        assert_eq!(contents.pos, [22.0, 32.0]);
        assert_eq!(contents.clip, [22.0, 32.0, 176.0, 76.0]);
        assert!(out.iter().all(|q| q.key != 0));
    }

    #[test]
    fn half_open_window_is_squashed_and_empty() {
        let mut p = params();
        p.openness = 0.5;
        let mut out = Vec::new();
        window_quads(&p, &mut out);
        assert!(out.iter().all(|q| q.tex == 1), "no contents while opening");
        let top = out.iter().map(|q| q.pos[1]).fold(f32::MAX, f32::min);
        assert_eq!(top, 45.0);
    }

    #[test]
    fn scrolled_contents_show_arrows() {
        let mut p = params();
        p.contents_size = [176.0, 300.0];
        p.oy = 24.0;
        let mut out = Vec::new();
        window_quads(&p, &mut out);
        let arrows = out.iter().filter(|q| q.src[2] == 16.0 && q.src[3] == 8.0).count();
        assert_eq!(arrows, 2, "up and down arrows");
    }

    #[test]
    fn closed_window_draws_nothing() {
        let mut p = params();
        p.openness = 0.0;
        let mut out = Vec::new();
        window_quads(&p, &mut out);
        assert!(out.is_empty());
    }
}
