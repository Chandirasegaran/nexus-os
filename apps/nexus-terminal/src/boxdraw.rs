//! Box drawing and block characters, drawn to the cell so that lines join
//! whatever the line height is.

/// Up, right, down, left for U+2500..U+257F: 0 none, 1 light, 2 heavy,
/// 3 double.
#[rustfmt::skip]
const LINES: [&str; 128] = [
    "0101","0202","1010","2020","0101","0202","1010","2020","0101","0202","1010","2020","0110","0210","0120","0220",
    "0011","0012","0021","0022","1100","1200","2100","2200","1001","1002","2001","2002","1110","1210","2110","1120",
    "2120","2210","1220","2220","1011","1012","2011","1021","2021","2012","1022","2022","0111","0112","0211","0212",
    "0121","0122","0221","0222","1101","1102","1201","1202","2101","2102","2201","2202","1111","1112","1211","1212",
    "2111","1121","2121","2112","2211","1122","1221","2212","1222","2122","2221","2222","0101","0202","1010","2020",
    "0303","3030","0310","0130","0330","0013","0031","0033","1300","3100","3300","1003","3001","3003","1310","3130",
    "3330","1013","3031","3033","0313","0131","0333","1303","3101","3303","1313","3131","3333","0110","0011","1001",
    "1100","0000","0000","0000","0001","1000","0100","0010","0002","2000","0200","0020","0201","1020","0102","2010",
];

pub fn handles(c: char) -> bool {
    matches!(c, '\u{2500}'..='\u{259f}')
}

/// Coverage (0..=255) for a `w` by `h` cell.
pub fn draw(c: char, w: usize, h: usize) -> Vec<u8> {
    let mut m = vec![0u8; w * h];
    let n = c as u32;
    let mut fill = |x0: usize, y0: usize, x1: usize, y1: usize, a: u8| {
        for y in y0..y1.min(h) {
            for x in x0..x1.min(w) {
                m[y * w + x] = m[y * w + x].max(a);
            }
        }
    };
    if n >= 0x2580 {
        let ex = |k: usize| (w * k + 4) / 8;
        let ey = |k: usize| (h * k + 4) / 8;
        let (hw, hh) = (w / 2, h / 2);
        // Quadrants: upper left 1, upper right 2, lower left 4, lower right 8.
        let quad = match n {
            0x2596 => 4,
            0x2597 => 8,
            0x2598 => 1,
            0x2599 => 13,
            0x259a => 9,
            0x259b => 7,
            0x259c => 11,
            0x259d => 2,
            0x259e => 6,
            0x259f => 14,
            _ => 0,
        };
        match n {
            0x2580 => fill(0, 0, w, hh, 255),
            0x2581..=0x2588 => fill(0, h - ey(n as usize - 0x2580), w, h, 255),
            0x2589..=0x258f => fill(0, 0, ex(0x2590 - n as usize), h, 255),
            0x2590 => fill(hw, 0, w, h, 255),
            0x2591..=0x2593 => fill(0, 0, w, h, ((n - 0x2590) * 64) as u8),
            0x2594 => fill(0, 0, w, ey(1), 255),
            0x2595 => fill(w - ex(1), 0, w, h, 255),
            _ => {
                if quad & 1 != 0 {
                    fill(0, 0, hw, hh, 255);
                }
                if quad & 2 != 0 {
                    fill(hw, 0, w, hh, 255);
                }
                if quad & 4 != 0 {
                    fill(0, hh, hw, h, 255);
                }
                if quad & 8 != 0 {
                    fill(hw, hh, w, h, 255);
                }
            }
        }
        return m;
    }
    let t = (w / 8).max(1);
    let (cx, cy) = (w.saturating_sub(t) / 2, h.saturating_sub(t) / 2);
    if (0x256d..=0x2573).contains(&n) {
        // Rounded corners and diagonals, by distance from the curve.
        let (fw, fh, ft) = (w as f32, h as f32, t as f32);
        let (mx, my) = (cx as f32 + ft / 2.0, cy as f32 + ft / 2.0);
        let r = mx.min(my);
        for y in 0..h {
            for x in 0..w {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                let diag = |a: f32| (a.abs() / (1.0 + (fh / fw).powi(2)).sqrt()).max(0.0);
                let d = match n {
                    0x2571 => diag(py - (fh - px * fh / fw)),
                    0x2572 => diag(py - px * fh / fw),
                    0x2573 => diag(py - (fh - px * fh / fw)).min(diag(py - px * fh / fw)),
                    _ => {
                        // Mirror every corner onto "down and right".
                        let px = if matches!(n, 0x256e | 0x256f) {
                            2.0 * mx - px
                        } else {
                            px
                        };
                        let py = if matches!(n, 0x256f | 0x2570) {
                            2.0 * my - py
                        } else {
                            py
                        };
                        let (ox, oy) = (mx + r, my + r);
                        if px <= ox && py <= oy {
                            ((px - ox).hypot(py - oy) - r).abs()
                        } else if px > ox {
                            (py - my).abs()
                        } else {
                            (px - mx).abs()
                        }
                    }
                };
                let a = (ft / 2.0 + 0.5 - d).clamp(0.0, 1.0);
                m[y * w + x] = (a * 255.0) as u8;
            }
        }
        return m;
    }
    let Some(spec) = LINES.get((n - 0x2500) as usize) else {
        return m;
    };
    let s: Vec<usize> = spec.bytes().map(|b| usize::from(b - b'0')).collect();
    let thick = |k: usize| if k == 2 { t * 2 } else { t };
    for (dir, &k) in s.iter().enumerate() {
        if k == 0 {
            continue;
        }
        let tk = thick(k);
        // A double line is two light ones.
        let offsets: &[isize] = if k == 3 { &[-1, 1] } else { &[0] };
        for &o in offsets {
            let shift = |v: usize| (v as isize + o * t as isize).max(0) as usize;
            let reach = if k == 3 { t } else { 0 };
            match dir {
                0 => {
                    let x = shift(cx.saturating_sub((tk - t) / 2));
                    fill(x, 0, x + tk, cy + t + reach, 255);
                }
                2 => {
                    let x = shift(cx.saturating_sub((tk - t) / 2));
                    fill(x, cy.saturating_sub(reach), x + tk, h, 255);
                }
                1 => {
                    let y = shift(cy.saturating_sub((tk - t) / 2));
                    fill(cx.saturating_sub(reach), y, w, y + tk, 255);
                }
                _ => {
                    let y = shift(cy.saturating_sub((tk - t) / 2));
                    fill(0, y, cx + t + reach, y + tk, 255);
                }
            }
        }
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_reach_the_edges_so_that_cells_join() {
        let (w, h) = (10, 24);
        let v = draw('│', w, h);
        assert!(v[..w].iter().any(|&a| a > 0) && v[w * (h - 1)..].iter().any(|&a| a > 0));
        let hline = draw('─', w, h);
        assert!((0..h).any(|y| hline[y * w] > 0 && hline[y * w + w - 1] > 0));
        for c in '\u{2500}'..='\u{259f}' {
            assert_eq!(draw(c, w, h).len(), w * h);
            assert_eq!(draw(c, 1, 1).len(), 1);
        }
        assert!(draw('█', w, h).iter().all(|&a| a == 255));
    }
}
