use super::{Frame, Ink, Ink::*, Line, centered};
use crate::wheel::Spin;
use std::f64::consts::TAU;

type Cell = (Ink, char);

fn line(cells: Vec<Cell>) -> Line {
    let mut runs = Line::new();
    for (ink, ch) in cells {
        if let Some((last, text)) = runs.last_mut()
            && *last == ink
        {
            text.push(ch);
        } else {
            runs.push((ink, ch.to_string()));
        }
    }
    runs
}

fn sector(i: usize, n: usize) -> Ink {
    // Keep the last and first wedges distinct where the palette wraps.
    let color = i % 6;
    Wedge(if i + 1 == n && color == 0 { 2 } else { color })
}

pub(super) fn draw(spin: &Spin, width: usize, height: usize) -> Frame {
    let ry = ((height - 3) / 2).min((width - 1) / 4 + 1).min(13);
    let rx = ((width - 1) / 2).min(2 * ry + 4);
    let cx = (width - 1) / 2;
    let n = spin.maps.len();
    let mut grid = vec![vec![(Cyan, ' '); width]; 2 * ry + 1];
    let mut edges = Vec::new();
    for (y, row) in grid.iter_mut().enumerate() {
        let dy = (ry as f64 - y as f64) / (ry as f64 + 0.35);
        let half = ((1.0 - dy * dy).sqrt() * rx as f64).round() as usize;
        edges.push(half);
        for (x, cell) in row
            .iter_mut()
            .enumerate()
            .take(cx + half + 1)
            .skip(cx - half)
        {
            let dx = (x as f64 - cx as f64) / rx as f64;
            let slot = (dx.atan2(dy) - spin.angle(0.0)) * n as f64 / TAU;
            let i = slot.round().rem_euclid(n as f64) as usize;
            *cell = (
                if spin.landed && i == spin.pointer {
                    Action
                } else {
                    sector(i, n)
                },
                ' ',
            );
        }
        let (left, right) = if dy.abs() < 0.3 {
            ('|', '|')
        } else if dy > 0.0 {
            ('/', '\\')
        } else {
            ('\\', '/')
        };
        row[cx - half] = (Cyan, left);
        row[cx + half] = (Cyan, right);
        if y == 0 || y == 2 * ry {
            row[cx - half..=cx + half].fill((Cyan, '-'));
        }
    }

    // One peg per boundary. Both pegs and labels follow the same angles
    // as the wedge backgrounds, so they cannot drift during deceleration.
    for i in 0..n {
        let a = spin.angle(i as f64 + 0.5);
        let (sin, cos) = a.sin_cos();
        for j in 1..=rx {
            let r = j as f64 / rx as f64;
            let x = (cx as f64 + rx as f64 * r * sin).round() as usize;
            let y = (ry as f64 - ry as f64 * r * cos).round() as usize;
            if j == rx {
                grid[y][x] = (White, 'o');
            } else if let Wedge(_) = grid[y][x].0 {
                grid[y][x].1 = '.';
            }
        }
    }
    grid[ry][cx - 1..=cx + 1].copy_from_slice(&[(Black, '('), (Action, '+'), (Black, ')')]);
    let mut taken = vec![vec![false; width]; grid.len()];
    taken[ry][cx - 1..=cx + 1].fill(true);
    for step in 0..n {
        let i = (spin.pointer + step) % n;
        let a = spin.angle(i as f64);
        let mid = cx as f64 + 0.69 * rx as f64 * a.sin();
        let row = (ry as f64 - 0.70 * ry as f64 * a.cos()).round() as usize;
        let name: String = spin.maps[i]
            .chars()
            .map(|c| {
                if c.is_ascii_graphic() {
                    c.to_ascii_uppercase()
                } else {
                    '?'
                }
            })
            .take(rx + 1)
            .collect();
        let ink = if i == spin.pointer {
            if spin.landed { Win } else { Action }
        } else {
            sector(i, n)
        };

        // Wider names can straddle a sector boundary. Try adjacent rows
        // before shortening a label, never overwrite another name or the hub.
        'label: for len in (1..=name.len().min(rx)).rev() {
            for y in [row, row - 1, row + 1] {
                if y == 0 || y == 2 * ry || 2 * edges[y] <= len {
                    continue;
                }
                let left = cx - edges[y] + 1;
                let right = cx + edges[y] - len;
                let x =
                    ((mid - (len - 1) as f64 / 2.0).round().max(0.0) as usize).clamp(left, right);
                if taken[y][x..x + len].iter().any(|b| *b) {
                    continue;
                }
                taken[y][x - 1..=x + len].fill(true);
                for (j, ch) in name.chars().take(len).enumerate() {
                    grid[y][x + j] = (
                        ink,
                        if j + 1 == len && len < name.len() {
                            '~'
                        } else {
                            ch
                        },
                    );
                }
                break 'label;
            }
        }
    }
    // The pointer is fixed to the frame, above the rotating pegs.
    grid[0][cx] = (Yellow, '▼');
    let padding = (height - grid.len() - 2) / 2;
    let mut result = vec![vec![(Cyan, " ".repeat(width))]; padding];
    result.push(vec![(Yellow, centered("─┬─", width))]);
    result.extend(grid.into_iter().map(line));
    let caption = if !spin.landed {
        format!("> {} <", spin.map().to_ascii_uppercase())
    } else if spin.map().eq_ignore_ascii_case("dm3") {
        "* DM3 *  RUSH QUAD!".into()
    } else {
        format!("* {} *", spin.map().to_ascii_uppercase())
    };
    result.push(vec![(
        if spin.landed { Green } else { Yellow },
        centered(&caption, width),
    )]);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wheel::{FRAME, Wheel};
    use unicode_width::UnicodeWidthStr;

    #[test]
    fn preview_names_rotate_under_a_fixed_pin_without_collisions() {
        let w = Wheel::preview();
        let mut landed = [false; 3];
        let mut first = None;
        let mut rotated = false;
        for tick in 0..370 {
            let spin = w.at(FRAME * tick);
            for (width, height) in [(30, 13), (36, 19), (45, 24), (58, 32)] {
                let board = draw(&spin, width, height);
                let mut lines: Vec<String> = board
                    .into_iter()
                    .map(|line| line.into_iter().map(|(_, text)| text).collect())
                    .collect();
                assert!(lines.len() <= height && lines.iter().all(|l| l.width() == width));
                lines.pop(); // exclude the readout below the wheel
                let cx = (width - 1) / 2;
                assert!(lines.iter().any(|line| line.chars().nth(cx) == Some('▼')));
                let board = lines.join("\n");
                for name in &spin.maps {
                    assert!(
                        board.contains(&name.to_ascii_uppercase()),
                        "missing {name} at {tick}\n{board}"
                    );
                }
                for name in &w.order[..spin.index] {
                    assert!(!board.contains(&name.to_ascii_uppercase()));
                }
                if spin.landed {
                    landed[spin.index] = true;
                    let winner = w.order[spin.index].to_ascii_uppercase();
                    let row = lines.iter().position(|row| row.contains(&winner)).unwrap();
                    let x = lines[row].find(&winner).unwrap();
                    assert!(row < height / 2 && (x..x + winner.len()).contains(&cx));
                }
                if width == 30 && spin.index == 0 {
                    let pos = board.find("DM3").unwrap();
                    rotated |= *first.get_or_insert(pos) != pos;
                }
            }
        }
        assert!(rotated && landed.iter().all(|v| *v));
    }
}
